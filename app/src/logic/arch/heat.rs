//! Where merged work struggled, laid over the architecture map: kbl-core's hotspots
//! (`Folder::architecture_hotspots_json`) read for one measure, as a five-step ramp, a rate in
//! words and a step glyph, so colour is never the only sign. Below the minimum sample a box
//! says "too few merges" and is hatched, never pale. Hotspots rank parts of the code, never
//! people or agents.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{Level, Part, Side};
use crate::logic::feature_graph::plural;

/// What the heat counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measure {
    /// Merges a later request reverted or a deploy rolled back.
    #[default]
    Revert,
    /// Rework items and fix checks the merges drew.
    Rework,
    /// Merges a later merge changed again within the follow-up days.
    Followups,
    /// Attempts under the merges that never finished or a person closed.
    Failed,
}

impl Measure {
    pub const ALL: [Measure; 4] = [Self::Revert, Self::Rework, Self::Followups, Self::Failed];

    pub fn key(self) -> &'static str {
        match self {
            Self::Revert => "revert",
            Self::Rework => "rework",
            Self::Followups => "followups",
            Self::Failed => "failed",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Revert => "Reverts",
            Self::Rework => "Rework",
            Self::Followups => "Changed again",
            Self::Failed => "Failed attempts",
        }
    }
}

/// The windows the map offers, in days; the first is the default.
pub const WINDOWS: [u32; 2] = [30, 90];
const DAY_MS: f64 = 86_400_000.0;

/// A window's days, or the default for one the map does not offer.
pub fn window_days(w: u32) -> u32 {
    if WINDOWS.contains(&w) { w } else { WINDOWS[0] }
}

/// The window ending at `now_ms`, as `(from_ms, to_ms)`.
pub fn window_of(days: u32, now_ms: f64) -> (f64, f64) {
    (
        (now_ms - f64::from(window_days(days)) * DAY_MS).max(0.0),
        now_ms,
    )
}

/// One element's counts, as kbl-core gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Heat {
    pub element: String,
    pub merged: u32,
    pub reverted: u32,
    pub rolled_back: u32,
    pub rework: u32,
    pub fix_checks: u32,
    pub failed_attempts: u32,
    pub followups: u32,
    pub examples: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Hot {
    pub min_sample: u32,
    pub followup_days: u64,
    pub elements: Vec<Heat>,
    pub moved: u32,
    pub unplaced: u32,
    pub omitted: usize,
}

pub fn parse_hot(text: &str) -> Result<Hot, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_owned());
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

impl Hot {
    pub fn of(&self, id: &str) -> Option<&Heat> {
        self.elements.iter().find(|h| h.element == id)
    }
}

impl Heat {
    /// What the measure counts here.
    pub fn count(&self, m: Measure) -> u32 {
        match m {
            Measure::Revert => self.reverted + self.rolled_back,
            Measure::Rework => self.rework + self.fix_checks,
            Measure::Followups => self.followups,
            Measure::Failed => self.failed_attempts,
        }
    }

    /// The count per merge, or None below the minimum sample.
    pub fn rate(&self, m: Measure, min: u32) -> Option<f64> {
        (self.merged >= min.max(1)).then(|| f64::from(self.count(m)) / f64::from(self.merged))
    }

    /// The example roots behind the measure, at most five each, without repeats.
    pub fn examples(&self, m: Measure) -> Vec<String> {
        let names: &[&str] = match m {
            Measure::Revert => &["reverted", "rolled_back"],
            Measure::Rework => &["rework", "fix_checks"],
            Measure::Followups => &["followups"],
            Measure::Failed => &["failed_attempts"],
        };
        let mut out: Vec<String> = Vec::new();
        for n in names {
            for id in self.examples.get(*n).into_iter().flatten() {
                if !out.contains(id) {
                    out.push(id.clone());
                }
            }
        }
        out
    }
}

/// The ramp step for a rate: 0 for none, then 1 to 4 at 10%, 25% and 50% per merge.
pub fn step(rate: f64) -> u8 {
    if rate <= 0.0 {
        0
    } else if rate < 0.10 {
        1
    } else if rate < 0.25 {
        2
    } else if rate < 0.50 {
        3
    } else {
        4
    }
}

/// The step glyph: one to four rising bars, none for step 0.
pub fn glyph(step: u8) -> &'static str {
    [
        "",
        "\u{2582}",
        "\u{2582}\u{2584}",
        "\u{2582}\u{2584}\u{2586}",
        "\u{2582}\u{2584}\u{2586}\u{2588}",
    ][usize::from(step.min(4))]
}

/// How a box shows the heat: its step (None below the sample) and the rate in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub step: Option<u8>,
    pub text: String,
}

/// An element's heat for the measure. An element no merged root touched shows "no merges".
pub fn shown(h: Option<&Heat>, m: Measure, min: u32) -> Shown {
    let Some(h) = h.filter(|h| h.merged > 0) else {
        return Shown {
            step: None,
            text: "no merges".into(),
        };
    };
    let n = h.count(m);
    let Some(rate) = h.rate(m, min) else {
        return Shown {
            step: None,
            text: format!("too few merges ({})", h.merged),
        };
    };
    let pct = (rate * 100.0).round();
    let text = match m {
        Measure::Revert => format!("reverted {pct}% of {}", h.merged),
        Measure::Followups => format!("changed again {pct}% of {}", h.merged),
        Measure::Rework => format!("{n} rework over {}", h.merged),
        Measure::Failed => format!("{n} failed over {}", h.merged),
    };
    Shown {
        step: Some(step(rate)),
        text,
    }
}

/// The legend under the bar: the measure, the window and what the steps mean.
pub fn legend(m: Measure, days: u32, follow_days: u64) -> String {
    let what = match m {
        Measure::Revert => "merges later reverted or rolled back".to_owned(),
        Measure::Rework => "rework items and fix checks per merge".to_owned(),
        Measure::Followups => format!("merges changed again within {follow_days} days"),
        Measure::Failed => "unfinished or closed attempts per merge".to_owned(),
    };
    format!(
        "Heat: {what}, over the last {} days. Steps: none, under 10%, under 25%, under 50%, 50% or more. Hatched boxes have too few merges to say.",
        window_days(days)
    )
}

/// The parts inside the level, hottest first by the measure, with what each shows. Parts
/// below the sample come after, by merges.
pub fn ranked<'a>(level: &'a Level, hot: &Hot, m: Measure) -> Vec<(&'a Part, Shown)> {
    let min = hot.min_sample;
    let mut out: Vec<(&Part, Shown, f64, u32)> = level
        .parts
        .iter()
        .filter(|p| p.side == Side::In)
        .map(|p| {
            let h = hot.of(&p.id);
            let rate = h.and_then(|h| h.rate(m, min)).unwrap_or(-1.0);
            (p, shown(h, m, min), rate, h.map_or(0, |h| h.merged))
        })
        .collect();
    out.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.3.cmp(&a.3))
            .then(a.0.name.cmp(&b.0.name))
    });
    out.into_iter().map(|(p, s, _, _)| (p, s)).collect()
}

/// The three hottest parts inside, with a step above 0, for the detail's "hottest inside".
pub fn hottest_inside<'a>(level: &'a Level, hot: &Hot, m: Measure) -> Vec<(&'a Part, Shown)> {
    ranked(level, hot, m)
        .into_iter()
        .filter(|(_, s)| s.step.is_some_and(|s| s > 0))
        .take(3)
        .collect()
}

/// Every count of one element, in words, for the detail.
pub fn counts_line(h: &Heat) -> String {
    let mut bits = vec![plural(h.merged as usize, "merge")];
    for (n, word) in [
        (h.reverted, "reverted"),
        (h.rolled_back, "rolled back"),
        (h.rework, "rework item"),
        (h.fix_checks, "fix check"),
        (h.failed_attempts, "failed attempt"),
        (h.followups, "changed again"),
    ] {
        if n == 0 {
            continue;
        }
        bits.push(match word {
            "reverted" | "rolled back" | "changed again" => format!("{n} {word}"),
            w => plural(n as usize, w),
        });
    }
    bits.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heat(merged: u32, reverted: u32) -> Heat {
        Heat {
            element: "core/graph".into(),
            merged,
            reverted,
            ..Heat::default()
        }
    }

    #[test]
    fn a_rate_steps_along_the_ramp() {
        assert_eq!(step(0.0), 0);
        assert_eq!(step(0.05), 1);
        assert_eq!(step(0.10), 2);
        assert_eq!(step(0.3), 3);
        assert_eq!(step(0.5), 4);
        assert_eq!(step(2.0), 4);
        assert_eq!(glyph(0), "");
        assert_eq!(glyph(4).chars().count(), 4);
    }

    #[test]
    fn every_box_says_its_rate_or_why_it_has_none() {
        let s = shown(Some(&heat(16, 5)), Measure::Revert, 5);
        assert_eq!(s.step, Some(3));
        assert_eq!(s.text, "reverted 31% of 16");
        let s = shown(Some(&heat(3, 3)), Measure::Revert, 5);
        assert_eq!((s.step, s.text.as_str()), (None, "too few merges (3)"));
        assert_eq!(shown(None, Measure::Revert, 5).text, "no merges");
        let mut h = heat(10, 0);
        h.rework = 3;
        h.fix_checks = 1;
        assert_eq!(shown(Some(&h), Measure::Rework, 5).text, "4 rework over 10");
        assert_eq!(shown(Some(&h), Measure::Revert, 5).step, Some(0));
    }

    #[test]
    fn examples_join_the_measures_counts_without_repeats() {
        let mut h = heat(5, 1);
        h.examples.insert("reverted".into(), vec!["w1".into()]);
        h.examples
            .insert("rolled_back".into(), vec!["w1".into(), "w2".into()]);
        assert_eq!(h.examples(Measure::Revert), ["w1", "w2"]);
        assert!(h.examples(Measure::Failed).is_empty());
    }

    #[test]
    fn the_answer_reads_and_an_error_does_not() {
        let hot = parse_hot(
            r#"{"from_ms":0,"to_ms":1,"min_sample":5,"followup_days":14,
                "elements":[{"element":"","merged":2,"reverted":1,"rolled_back":0,"rework":0,
                "fix_checks":0,"failed_attempts":0,"followups":0,"examples":{"reverted":["w1"]}}],
                "moved":1,"unplaced":0,"omitted":0}"#,
        )
        .unwrap();
        assert_eq!(hot.of("").unwrap().reverted, 1);
        assert_eq!(hot.moved, 1);
        assert_eq!(parse_hot(r#"{"error":"bad_tree"}"#), Err("bad_tree".into()));
    }

    #[test]
    fn a_window_is_one_the_map_offers() {
        assert_eq!(window_days(90), 90);
        assert_eq!(window_days(7), 30);
        assert_eq!(window_of(30, 40.0 * DAY_MS), (10.0 * DAY_MS, 40.0 * DAY_MS));
        assert_eq!(window_of(90, DAY_MS).0, 0.0);
        assert!(
            legend(Measure::Followups, 90, 14).contains("within 14 days, over the last 90 days")
        );
    }

    #[test]
    fn counts_read_as_words() {
        let mut h = heat(6, 1);
        h.rework = 2;
        assert_eq!(counts_line(&h), "6 merges, 1 reverted, 2 rework items");
    }
}
