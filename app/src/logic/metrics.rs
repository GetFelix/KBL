//! Stage times and the words for them. The fold computes the figures from accepted records
//! (docs/metrics.md); this file only words them. A team figure: nothing here names an agent
//! or a person.

use super::card::lead;
use super::plural;
use crate::model::{ItemRow, StageTime};

/// Finished stays a stage needs before its own p50 and p85 colour an age.
pub const MIN_HISTORY: u32 = 5;
/// How many days of finished stays the board's ages are measured against.
pub const BASELINE_DAYS: u32 = 30;

/// The stages that have an age, with the name the footer gives each.
const STAGE_NAMES: [(&str, &str); 7] = [
    ("proposed", "Proposed"),
    ("triage", "Triage"),
    ("needs_you", "Needs you"),
    ("blocked", "Blocked"),
    ("ready", "Ready"),
    ("held", "Held by an agent"),
    ("in_review", "In review"),
];

/// A stage's name as the Metrics tables write it, for the stages a stay is measured in.
pub fn stage_label_for(stage: &str) -> Option<&'static str> {
    stage_name(stage)
}

fn stage_name(stage: &str) -> Option<&'static str> {
    STAGE_NAMES
        .iter()
        .find(|(s, _)| *s == stage)
        .map(|(_, n)| *n)
}

/// A span as its two largest units: `45s`, `12m`, `3h 20m`, `2d 4h`. None is no figure.
pub fn duration(ms: Option<f64>) -> String {
    let Some(ms) = ms else { return "—".into() };
    let s = (ms / 1000.0).round() as i64;
    if s < 60 {
        return format!("{s}s");
    }
    let m = (s as f64 / 60.0).round() as i64;
    if m < 60 {
        return format!("{m}m");
    }
    let h = m / 60;
    if h < 24 {
        return if m % 60 != 0 {
            format!("{h}h {}m", m % 60)
        } else {
            format!("{h}h")
        };
    }
    let d = h / 24;
    if h % 24 != 0 {
        format!("{d}d {}h", h % 24)
    } else {
        format!("{d}d")
    }
}

/// `duration` of a known span.
pub fn dur(ms: f64) -> String {
    duration(Some(ms))
}

/// A stage's own p50 and p85, from enough finished stays to mean something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Baseline {
    pub p50: f64,
    pub p85: f64,
}

/// Each stage's p50 and p85, in the order the fold reported the stages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Baselines(Vec<(String, Baseline)>);

impl Baselines {
    pub fn get(&self, stage: &str) -> Option<Baseline> {
        self.0.iter().find(|(s, _)| s == stage).map(|(_, b)| *b)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, Baseline)> {
        self.0.iter().map(|(s, b)| (s.as_str(), *b))
    }
}

/// Each stage's p50 and p85, for the stages with at least `MIN_HISTORY` finished stays.
pub fn baselines(stages: &[StageTime]) -> Baselines {
    Baselines(
        stages
            .iter()
            .filter(|s| s.n >= MIN_HISTORY)
            .filter_map(|s| {
                Some((
                    s.stage.clone(),
                    Baseline {
                        p50: s.p50_ms?,
                        p85: s.p85_ms?,
                    },
                ))
            })
            .collect(),
    )
}

/// How an age compares to its stage: past the p85, past the p50, or neither (or no history to say).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgeTone {
    P50,
    P85,
}

impl AgeTone {
    /// `p50` or `p85`, as the words and the data attributes say it.
    pub fn name(self) -> &'static str {
        match self {
            AgeTone::P50 => "p50",
            AgeTone::P85 => "p85",
        }
    }
}

pub fn age_tone(age_ms: f64, b: Option<Baseline>) -> Option<AgeTone> {
    let b = b?;
    if age_ms > b.p85 {
        Some(AgeTone::P85)
    } else if age_ms > b.p50 {
        Some(AgeTone::P50)
    } else {
        None
    }
}

/// How long an item has sat in its stage. Done and Closed have no age.
pub fn stage_age(i: &ItemRow, now: f64) -> Option<f64> {
    let since = i.stage_since_ms?;
    stage_name(&i.stage)?;
    // The tracker's clock can be ahead of this one.
    Some((now - since).max(0.0))
}

/// A card's age in its stage, such as `3h in stage, past p85`. The words carry the tone, so it does not rest on colour.
pub fn age_text(i: &ItemRow, now: f64, b: Option<Baseline>) -> Option<(String, Option<AgeTone>)> {
    let age = stage_age(i, now)?;
    let tone = age_tone(age, b);
    let past = tone
        .map(|t| format!(", past {}", t.name()))
        .unwrap_or_default();
    Some((format!("{} in stage{past}", dur(age)), tone))
}

/// What a column says under its title: its oldest item and the team's own p50 and p85, or that
/// it has no history yet. None for a stage with no age.
pub fn column_stats(
    stage: &str,
    items: &[ItemRow],
    now: f64,
    b: Option<Baseline>,
) -> Option<String> {
    stage_name(stage)?;
    let oldest = items
        .iter()
        .filter_map(|i| stage_age(i, now))
        .fold(None, |m: Option<f64>, a| Some(m.map_or(a, |m| m.max(a))))
        .map(|a| format!("oldest {}", dur(a)));
    let team = b.map_or("no history yet".to_string(), |b| {
        format!("p50 {} · p85 {}", dur(b.p50), dur(b.p85))
    });
    Some(
        oldest
            .into_iter()
            .chain([team])
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// The stage whose oldest item is furthest past that stage's own p85.
#[derive(Clone, Debug, PartialEq)]
pub struct Slowest {
    pub stage: String,
    pub over: f64,
    pub oldest: f64,
    pub p85: f64,
}

/// The stage whose oldest item is furthest past that stage's own p85, or None when none is past it.
pub fn slowest_stage(items: &[ItemRow], now: f64, base: &Baselines) -> Option<Slowest> {
    let mut worst: Option<Slowest> = None;
    for (stage, b) in base.iter() {
        let oldest = items
            .iter()
            .filter(|i| i.stage == stage)
            .filter_map(|i| stage_age(i, now))
            .fold(None, |m: Option<f64>, a| Some(m.map_or(a, |m| m.max(a))));
        let Some(oldest) = oldest else { continue };
        if b.p85 <= 0.0 {
            continue;
        }
        let over = oldest / b.p85;
        if over > 1.0 && worst.as_ref().is_none_or(|w| over > w.over) {
            worst = Some(Slowest {
                stage: stage.to_string(),
                over,
                oldest,
                p85: b.p85,
            });
        }
    }
    worst
}

/// What holds one stage up, in its own terms.
fn cause(stage: &str, rows: &[&ItemRow], all: &[ItemRow], paused: bool) -> String {
    let n = rows.len();
    match stage {
        "in_review" => {
            let idle = rows
                .iter()
                .filter(|i| i.pr_waits.as_deref() == Some("ci_green_no_reviewer"))
                .count();
            let unmerged = rows
                .iter()
                .filter(|i| i.pr_waits.as_deref() == Some("approved_not_merged"))
                .count();
            let mut parts = vec![];
            if idle > 0 {
                parts.push(format!("{idle} with no reviewer"));
            }
            if unmerged > 0 {
                parts.push(format!("{unmerged} approved and not merged"));
            }
            let extra = if parts.is_empty() {
                String::new()
            } else {
                format!(", {}", parts.join(", "))
            };
            format!("{} waiting{extra}", plural(n, "PR", "PRs"))
        }
        "needs_you" => format!("{} on a person", plural(n, "item waits", "items wait")),
        "blocked" => {
            let top = all.iter().filter(|i| i.root_blocker).min_by(|a, b| {
                b.holds_up
                    .unwrap_or(0)
                    .cmp(&a.holds_up.unwrap_or(0))
                    .then_with(|| a.id.cmp(&b.id))
            });
            let extra = top
                .map(|t| format!(", {} holds up {}", lead(t), t.holds_up.unwrap_or(0)))
                .unwrap_or_default();
            format!("{} held back{extra}", plural(n, "item", "items"))
        }
        "ready" => format!(
            "{} for an agent{}",
            plural(n, "item waits", "items wait"),
            if paused {
                ", and review is full so agents are paused"
            } else {
                ""
            }
        ),
        "held" => format!("{} with agents", plural(n, "item", "items")),
        _ => format!("{} not accepted yet", plural(n, "item", "items")),
    }
}

/// The footer's sentence: the slowest stage and why it is slow. It names stages and items,
/// never an agent or a person.
pub fn binding_stage(items: &[ItemRow], now: f64, base: &Baselines, paused: bool) -> String {
    if base.is_empty() {
        return "Too little history yet to name the slowest stage.".into();
    }
    let Some(worst) = slowest_stage(items, now, base) else {
        return "No stage is past its usual time.".into();
    };
    let rows: Vec<&ItemRow> = items.iter().filter(|i| i.stage == worst.stage).collect();
    format!(
        "Slowest to move: {}, {}. Oldest {}, past the team's p85 of {}.",
        stage_name(&worst.stage).unwrap_or(&worst.stage),
        cause(&worst.stage, &rows, items, paused),
        dur(worst.oldest),
        dur(worst.p85)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 3_600_000.0;

    fn item(id: &str, stage: &str, since: Option<f64>) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: id.into(),
            stage: stage.into(),
            stage_since_ms: since,
            ..Default::default()
        }
    }

    fn st(stage: &str, n: u32, p50: f64, p85: f64) -> StageTime {
        StageTime {
            stage: stage.into(),
            n,
            p50_ms: Some(p50),
            p85_ms: Some(p85),
        }
    }

    #[test]
    fn a_column_names_its_oldest_item_and_the_team_figures() {
        const H: f64 = 3_600_000.0;
        let now = 100.0 * H;
        let base = baselines(&[st("in_review", 6, 2.0 * H, 10.0 * H)]);
        let at = |h: f64| item("x", "in_review", Some(now - h * H));
        assert_eq!(
            column_stats(
                "in_review",
                &[at(3.0), at(11.0)],
                now,
                base.get("in_review")
            )
            .unwrap(),
            "oldest 11h · p50 2h · p85 10h"
        );
        assert_eq!(
            column_stats("triage", &[], now, None).unwrap(),
            "no history yet"
        );
        assert_eq!(column_stats("done", &[], now, None), None);
    }

    #[test]
    fn durations_keep_their_two_largest_units() {
        assert_eq!(duration(None), "—");
        assert_eq!(dur(45_000.0), "45s");
        assert_eq!(dur(12.0 * 60_000.0), "12m");
        assert_eq!(dur(3.0 * H + 20.0 * 60_000.0), "3h 20m");
        assert_eq!(dur(3.0 * H), "3h");
        assert_eq!(dur(52.0 * H), "2d 4h");
        assert_eq!(dur(48.0 * H), "2d");
    }

    #[test]
    fn a_stage_needs_five_finished_stays_for_a_baseline() {
        let b = baselines(&[
            st("ready", 4, H, 2.0 * H),
            st("held", 5, H, 2.0 * H),
            StageTime {
                stage: "triage".into(),
                n: 9,
                p50_ms: None,
                p85_ms: None,
            },
        ]);
        assert_eq!(b.get("ready"), None);
        assert_eq!(
            b.get("held"),
            Some(Baseline {
                p50: H,
                p85: 2.0 * H
            })
        );
        assert_eq!(b.get("triage"), None);
    }

    #[test]
    fn ages_take_their_tone_from_the_stage() {
        let b = Some(Baseline {
            p50: H,
            p85: 2.0 * H,
        });
        assert_eq!(age_tone(0.5 * H, b), None);
        assert_eq!(age_tone(1.5 * H, b), Some(AgeTone::P50));
        assert_eq!(age_tone(3.0 * H, b), Some(AgeTone::P85));
        assert_eq!(age_tone(3.0 * H, None), None);
        let i = item("a", "held", Some(0.0));
        assert_eq!(
            age_text(&i, 3.0 * H, b),
            Some(("3h in stage, past p85".into(), Some(AgeTone::P85)))
        );
        assert_eq!(stage_age(&item("d", "done", Some(0.0)), H), None);
        assert_eq!(
            stage_age(&item("f", "held", Some(2.0 * H)), H),
            Some(0.0),
            "a tracker clock ahead of this one is no age"
        );
    }

    #[test]
    fn the_footer_names_the_stage_furthest_past_its_p85() {
        let base = baselines(&[st("ready", 5, H, 2.0 * H), st("held", 5, H, 2.0 * H)]);
        let items = vec![item("a", "ready", Some(0.0)), item("b", "held", Some(H))];
        assert_eq!(
            binding_stage(&items, 5.0 * H, &base, false),
            "Slowest to move: Ready, 1 item waits for an agent. Oldest 5h, past the team's p85 of 2h."
        );
        assert_eq!(
            binding_stage(&items, 5.0 * H, &base, true),
            "Slowest to move: Ready, 1 item waits for an agent, and review is full so agents are paused. Oldest 5h, past the team's p85 of 2h."
        );
        assert_eq!(
            binding_stage(&items, H, &base, false),
            "No stage is past its usual time."
        );
        assert_eq!(
            binding_stage(&items, H, &Baselines::default(), false),
            "Too little history yet to name the slowest stage."
        );
    }

    #[test]
    fn a_slow_review_says_what_the_requests_wait_on() {
        let base = baselines(&[st("in_review", 5, H, 2.0 * H)]);
        let mut a = item("a", "in_review", Some(0.0));
        a.pr_waits = Some("ci_green_no_reviewer".into());
        let mut b = item("b", "in_review", Some(0.0));
        b.pr_waits = Some("approved_not_merged".into());
        assert_eq!(
            binding_stage(&[a, b], 3.0 * H, &base, false),
            "Slowest to move: In review, 2 PRs waiting, 1 with no reviewer, 1 approved and not merged. Oldest 3h, past the team's p85 of 2h."
        );
    }
}
