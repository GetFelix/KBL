//! Home's two charts and their axes: the aging work in progress and the cumulative flow, from
//! the TypeScript page's `home.ts`. Pure: the view draws what these return, and the words a screen
//! reader hears come from here too.

use std::collections::BTreeMap;

use super::by_id;
use super::card::lead;
use super::home::{FLOW, WAITS};
use super::list::nested_ids;
use super::metrics::{AgeTone, Baseline, Baselines, age_tone, dur, stage_age};
use super::stages::stage_label;
use crate::model::{CumulativeFlow, FlowDay, ItemRow};

/// One open item on the aging chart: how long it has sat in its stage, from the recorded stage entry.
#[derive(Clone, Debug, PartialEq)]
pub struct AgePoint {
    pub id: String,
    /// The upstream ref or KBL id the board shows.
    pub lead: String,
    pub title: String,
    pub stage: &'static str,
    pub age: f64,
    pub tone: Option<AgeTone>,
}

/// One column of the aging chart. `base` is None for a stage with too little history, which
/// then draws no p50 or p85 line.
#[derive(Clone, Debug, PartialEq)]
pub struct AgingStage {
    pub stage: &'static str,
    pub label: String,
    pub base: Option<Baseline>,
    /// Oldest first.
    pub points: Vec<AgePoint>,
}

fn oldest_first(x: &AgePoint, y: &AgePoint) -> std::cmp::Ordering {
    y.age.total_cmp(&x.age).then_with(|| by_id(&x.id, &y.id))
}

/// The open items by stage with their ages, in the flow strip's stages and counted the way it counts them.
pub fn aging_points(items: &[ItemRow], now: f64, base: &Baselines) -> Vec<AgingStage> {
    FLOW.iter()
        .chain(WAITS.iter())
        .map(|&stage| {
            let rows: Vec<&ItemRow> = items.iter().filter(|i| i.stage == stage).collect();
            let nested = nested_ids(&rows);
            let b = base.get(stage);
            let mut points: Vec<AgePoint> = rows
                .iter()
                .filter(|i| !nested.contains(&i.id))
                .filter_map(|i| {
                    let age = stage_age(i, now)?;
                    Some(AgePoint {
                        id: i.id.clone(),
                        lead: lead(i),
                        title: i.title.clone(),
                        stage,
                        age,
                        tone: age_tone(age, b),
                    })
                })
                .collect();
            points.sort_by(oldest_first);
            AgingStage {
                stage,
                label: stage_label(stage),
                base: b,
                points,
            }
        })
        .collect()
}

/// How many dots the aging chart draws; the rest stay in the stage's own list.
pub const AGING_DOTS: usize = 300;

/// The `n` oldest points over all stages, and how many were left out. Each stage keeps its own order.
pub fn cap_aging(stages: Vec<AgingStage>, n: usize) -> (Vec<AgingStage>, usize) {
    let mut all: Vec<&AgePoint> = stages.iter().flat_map(|g| &g.points).collect();
    if all.len() <= n {
        return (stages, 0);
    }
    all.sort_by(|x, y| oldest_first(x, y));
    let hidden = all.len() - n;
    let keep: std::collections::BTreeSet<String> = all[..n].iter().map(|p| p.id.clone()).collect();
    let stages = stages
        .into_iter()
        .map(|mut g| {
            g.points.retain(|p| keep.contains(&p.id));
            g
        })
        .collect();
    (stages, hidden)
}

/// The aging chart in words: the oldest item, then how many sit past their stage's p85.
pub fn aging_text(stages: &[AgingStage], hidden: usize) -> String {
    let all: Vec<&AgePoint> = stages.iter().flat_map(|g| &g.points).collect();
    let Some(oldest) = all
        .iter()
        .copied()
        .reduce(|a, b| if b.age > a.age { b } else { a })
    else {
        return "Aging work in progress: no open item has a recorded stage entry.".into();
    };
    let late = all.iter().filter(|p| p.tone == Some(AgeTone::P85)).count();
    let stale = all.iter().filter(|p| p.tone == Some(AgeTone::P50)).count();
    let part = if hidden > 0 {
        format!(" The {hidden} youngest are not drawn.")
    } else {
        String::new()
    };
    format!(
        "Aging work in progress: {} open items. Oldest is {} in {} for {}. {late} past their stage's p85, {stale} more past its p50.{part}",
        all.len() + hidden,
        oldest.lead,
        stage_label(oldest.stage),
        dur(oldest.age),
    )
}

/// The stages a cumulative flow stacks, bottom first: furthest along at the bottom.
pub const FLOW_BANDS: [&str; 7] = [
    "in_review",
    "held",
    "ready",
    "blocked",
    "needs_you",
    "triage",
    "proposed",
];

/// Reads the fold's `flow_json` answer, or None when it is not one.
pub fn cumulative_flow(json: &str) -> Option<CumulativeFlow> {
    #[derive(serde::Deserialize)]
    struct Day {
        end_ms: f64,
        #[serde(default)]
        counts: BTreeMap<String, u32>,
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        #[serde(default)]
        partial: bool,
        per_day: Vec<Day>,
    }
    let r: Answer = serde_json::from_str(json).ok()?;
    Some(CumulativeFlow {
        partial: r.partial,
        days: r
            .per_day
            .into_iter()
            .map(|d| FlowDay {
                total: FLOW_BANDS
                    .iter()
                    .map(|st| d.counts.get(*st).copied().unwrap_or(0))
                    .sum(),
                end_ms: d.end_ms,
                counts: d.counts,
            })
            .collect(),
    })
}

/// One day's count in one stage.
pub fn count(d: &FlowDay, stage: &str) -> u32 {
    d.counts.get(stage).copied().unwrap_or(0)
}

/// The cumulative flow in words: the open total then and now, and the stage that moved most.
pub fn flow_text(f: Option<&CumulativeFlow>) -> String {
    let Some((first, last)) = f.and_then(|f| Some((f.days.first()?, f.days.last()?))) else {
        return "Cumulative flow: no history yet.".into();
    };
    let f = f.expect("days came from it");
    let delta = last.total as i64 - first.total as i64;
    let trend = match delta {
        0 => "unchanged".to_string(),
        d => format!("{} {}", if d > 0 { "up" } else { "down" }, d.abs()),
    };
    let mut top: Option<(&str, i64)> = None;
    for st in FLOW_BANDS {
        let by = count(last, st) as i64 - count(first, st) as i64;
        if by != 0 && top.is_none_or(|(_, t)| by.abs() > t.abs()) {
            top = Some((st, by));
        }
    }
    let moved = top.map_or(String::new(), |(st, by)| {
        format!(
            " {} moved most, {} {}.",
            stage_label(st),
            if by > 0 { "up" } else { "down" },
            by.abs()
        )
    });
    format!(
        "Open items at 24 h steps over the last {} days: {} at the start, {} now, {trend}.{moved}{}",
        f.days.len(),
        first.total,
        last.total,
        if f.partial {
            " The earliest days may undercount."
        } else {
            ""
        }
    )
}

/// The step sizes a duration axis may use, in seconds: whole seconds, minutes, hours and days.
const DURATION_STEPS_S: [f64; 30] = [
    1.0,
    2.0,
    5.0,
    10.0,
    15.0,
    30.0,
    60.0,
    120.0,
    300.0,
    600.0,
    900.0,
    1800.0,
    3600.0,
    7200.0,
    10_800.0,
    21_600.0,
    43_200.0,
    86_400.0,
    172_800.0,
    604_800.0,
    1_209_600.0,
    2_592_000.0,
    7_776_000.0,
    15_552_000.0,
    31_536_000.0,
    63_072_000.0,
    157_680_000.0,
    315_360_000.0,
    630_720_000.0,
    1_576_800_000.0,
];

const COUNT_STEPS: [f64; 12] = [
    1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0,
];

/// Round tick values from 0 up to the first one at or above `max`, at most `limit` steps.
fn nice_ticks(max: f64, steps: impl Iterator<Item = f64> + Clone, limit: usize) -> Vec<f64> {
    let want = max.max(1.0);
    let last = steps.clone().last().unwrap_or(1.0);
    let step = steps
        .into_iter()
        .find(|s| (want / s).ceil() <= limit as f64)
        .unwrap_or(last);
    let mut ticks = Vec::new();
    let mut t = 0.0;
    while t < want + step {
        ticks.push(t);
        if t >= want {
            break;
        }
        t += step;
    }
    ticks
}

/// Ticks for a duration axis (ms): 0, 30s, 1m, 2h and so on, never 36s. The last tick is the axis top.
pub fn duration_ticks(max_ms: f64) -> Vec<f64> {
    nice_ticks(max_ms, DURATION_STEPS_S.iter().map(|s| s * 1000.0), 4)
}

/// Ticks for a count axis: 0, 5, 10 and so on.
pub fn count_ticks(max: f64) -> Vec<f64> {
    nice_ticks(max, COUNT_STEPS.iter().copied(), 4)
}

/// A tick's label in its own whole unit: 30s, 5m, 2h, 7d, 90d, 3y (a year is 365 days).
pub fn tick_label(ms: f64) -> String {
    if ms == 0.0 {
        return "0".into();
    }
    for (unit, size) in [
        ("y", 31_536_000_000.0),
        ("d", 86_400_000.0),
        ("h", 3_600_000.0),
        ("m", 60_000.0),
    ] {
        if ms % size == 0.0 {
            return format!("{}{unit}", ms / size);
        }
    }
    format!("{}s", (ms / 1000.0).round())
}

/// Horizontal offsets that stack dots without overlap: each dot, in order, takes the nearest
/// free slot (0, +1, -1, +2, ...) among those within `slots` of the middle. `ys` are the dots'
/// heights in px.
pub fn swarm(ys: &[f64], diameter: f64, slots: i64) -> Vec<i64> {
    let mut placed: Vec<(i64, f64)> = Vec::new();
    ys.iter()
        .map(|&y| {
            let mut pick = 0;
            for k in 0..=2 * slots {
                let x = if k == 0 {
                    0
                } else {
                    (if k % 2 == 1 { 1 } else { -1 }) * ((k + 1) / 2)
                };
                if x.abs() > slots {
                    break;
                }
                pick = x;
                if !placed
                    .iter()
                    .any(|&(qx, qy)| ((qx - x) as f64 * diameter).hypot(qy - y) < diameter)
                {
                    break;
                }
            }
            placed.push((pick, y));
            pick
        })
        .collect()
}

/// Days with data needed before the cumulative flow draws a plot; fewer is a short note instead.
pub const FLOW_MIN_DAYS: usize = 3;

/// The cumulative flow from its first day with open items. `plot` is false while fewer than
/// `FLOW_MIN_DAYS` days have data, so a day or two does not stretch over fourteen empty slots.
pub fn flow_window(f: Option<&CumulativeFlow>) -> (Option<CumulativeFlow>, bool) {
    let Some(f) = f else { return (None, false) };
    let Some(first) = f.days.iter().position(|d| d.total > 0) else {
        return (
            Some(CumulativeFlow {
                days: vec![],
                partial: f.partial,
            }),
            false,
        );
    };
    let days = f.days[first..].to_vec();
    let plot = days.len() >= FLOW_MIN_DAYS;
    (
        Some(CumulativeFlow {
            days,
            partial: f.partial,
        }),
        plot,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StageTime;

    const S: f64 = 1000.0;
    const M: f64 = 60.0 * S;
    const H: f64 = 60.0 * M;
    const D: f64 = 24.0 * H;
    const NOW: f64 = 100.0 * H;

    fn labels(t: &[f64]) -> Vec<String> {
        t.iter().map(|&v| tick_label(v)).collect()
    }

    #[test]
    fn duration_ticks_are_round_values_in_one_whole_unit() {
        assert_eq!(
            labels(&duration_ticks(36.0 * S)),
            ["0", "10s", "20s", "30s", "40s"]
        );
        assert_eq!(labels(&duration_ticks(61.0 * S)), ["0", "30s", "1m", "90s"]);
        assert_eq!(
            labels(&duration_ticks(7.0 * M)),
            ["0", "2m", "4m", "6m", "8m"]
        );
        for max in [
            1.0,
            36.0 * S,
            61.0 * S,
            7.0 * M,
            3.0 * H + 1.0,
            40.0 * H,
            9.0 * D,
            20.0 * D,
        ] {
            let t = duration_ticks(max);
            assert_eq!(t[0], 0.0);
            assert!(t.len() <= 6, "{max}: {} ticks", t.len());
            assert!(*t.last().unwrap() >= max, "{max}: the axis covers the data");
        }
    }

    #[test]
    fn any_range_from_seconds_to_years_gets_three_to_six_ticks() {
        let y = 365.0 * D;
        for max in [45.0 * S, 50.0 * M, 20.0 * H, 9.0 * D, 1116.0 * D, 5.0 * y] {
            let t = duration_ticks(max);
            assert!((3..=6).contains(&t.len()), "{max}: {:?}", labels(&t));
            assert!(t.windows(2).all(|w| w[1] > w[0]));
        }
        assert_eq!(
            labels(&duration_ticks(1116.0 * D)),
            ["0", "1y", "2y", "3y", "4y"]
        );
        assert_eq!(labels(&duration_ticks(60.0 * D)), ["0", "30d", "60d"]);
    }

    #[test]
    fn tick_labels_pick_the_largest_whole_unit() {
        assert_eq!(
            labels(&[0.0, 30.0 * S, 5.0 * M, 2.0 * H, 36.0 * H, 7.0 * D]),
            ["0", "30s", "5m", "2h", "36h", "7d"]
        );
    }

    #[test]
    fn count_ticks_are_round_and_cover_the_data() {
        assert_eq!(count_ticks(0.0), [0.0, 1.0]);
        assert_eq!(count_ticks(42.0), [0.0, 20.0, 40.0, 60.0]);
        assert_eq!(count_ticks(7.0), [0.0, 2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn dots_at_the_same_height_spread_sideways() {
        let xs = swarm(&[100.0; 21], 9.0, 5);
        let first: std::collections::BTreeSet<i64> = xs[..11].iter().copied().collect();
        assert_eq!(first.len(), 11, "the first eleven take the eleven slots");
        assert_eq!(swarm(&[100.0, 20.0], 9.0, 5), [0, 0]);
        assert_eq!(swarm(&[100.0, 104.0], 9.0, 5), [0, 1]);
        assert_eq!(swarm(&[100.0, 100.0], 9.0, 0), [0, 0]);
    }

    fn day(end_ms: f64, counts: &[(&str, u32)]) -> FlowDay {
        FlowDay {
            end_ms,
            counts: counts.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            total: counts.iter().map(|(_, v)| v).sum(),
        }
    }

    fn flow(days: Vec<FlowDay>) -> CumulativeFlow {
        CumulativeFlow {
            partial: false,
            days,
        }
    }

    #[test]
    fn the_flow_starts_at_its_first_day_with_data_and_plots_from_three_days() {
        let empty: Vec<FlowDay> = (0..13).map(|i| day(i as f64, &[])).collect();
        let mut d = empty.clone();
        d.push(day(13.0, &[("ready", 4)]));
        let (one, plot) = flow_window(Some(&flow(d)));
        assert_eq!(one.unwrap().days.len(), 1);
        assert!(!plot);
        let mut d = empty[2..].to_vec();
        d.extend([
            day(11.0, &[("ready", 1)]),
            day(12.0, &[("ready", 2)]),
            day(13.0, &[("ready", 4)]),
        ]);
        let (three, plot) = flow_window(Some(&flow(d)));
        assert_eq!(three.unwrap().days.len(), 3);
        assert!(plot);
        let gap = flow(vec![
            day(0.0, &[("ready", 1)]),
            day(1.0, &[]),
            day(2.0, &[("ready", 1)]),
        ]);
        assert_eq!(flow_window(Some(&gap)).0.unwrap().days.len(), 3);
        assert_eq!(
            flow_window(Some(&flow(vec![day(0.0, &[]), day(1.0, &[])]))),
            (Some(flow(vec![])), false)
        );
        assert_eq!(flow_window(None), (None, false));
    }

    #[test]
    fn the_legend_order_covers_every_band() {
        let mut order: Vec<&str> = FLOW.iter().chain(WAITS.iter()).copied().collect();
        assert_eq!(
            order,
            [
                "triage",
                "proposed",
                "ready",
                "held",
                "in_review",
                "needs_you",
                "blocked"
            ]
        );
        order.sort();
        let mut bands = FLOW_BANDS.to_vec();
        bands.sort();
        assert_eq!(order, bands);
    }

    fn item(id: &str, stage: &str, hours_in: Option<f64>, parent: Option<&str>) -> ItemRow {
        ItemRow {
            id: id.into(),
            title: format!("title {id}"),
            stage: stage.into(),
            stage_since_ms: hours_in.map(|h| NOW - h * H),
            parent: parent.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn aging_points_list_each_open_item_by_stage_oldest_first() {
        let base = super::super::metrics::baselines(&[StageTime {
            stage: "ready".into(),
            n: 100,
            p50_ms: Some(H),
            p85_ms: Some(4.0 * H),
        }]);
        let items = [
            item("r1", "ready", Some(5.0), None),
            item("r2", "ready", Some(2.0), None),
            item("r3", "ready", Some(0.5), None),
            item("t1", "triage", Some(9.0), None),
            item("t1-child", "triage", Some(1.0), Some("t1")),
            item("d1", "done", None, None),
            item("n1", "ready", None, None),
        ];
        let stages = aging_points(&items, NOW, &base);
        assert_eq!(
            stages.iter().map(|g| g.stage).collect::<Vec<_>>(),
            [
                "triage",
                "proposed",
                "ready",
                "held",
                "in_review",
                "needs_you",
                "blocked"
            ]
        );
        let ready = &stages[2];
        assert_eq!(
            ready
                .points
                .iter()
                .map(|p| (p.id.as_str(), p.age / H, p.tone))
                .collect::<Vec<_>>(),
            [
                ("r1", 5.0, Some(AgeTone::P85)),
                ("r2", 2.0, Some(AgeTone::P50)),
                ("r3", 0.5, None)
            ]
        );
        assert!(ready.base.is_some());
        assert_eq!(stages[0].base, None, "no history, no lines");
        assert_eq!(
            stages[0]
                .points
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["t1"],
            "a child in its root's stage is not a dot of its own"
        );
        assert!(stages[1].points.is_empty());
    }

    #[test]
    fn the_aging_chart_keeps_the_oldest_dots_when_capped() {
        let items = [
            item("a", "ready", Some(9.0), None),
            item("b", "held", Some(7.0), None),
            item("c", "ready", Some(1.0), None),
            item("d", "triage", Some(3.0), None),
        ];
        let stages = aging_points(&items, NOW, &Baselines::default());
        let (cap, hidden) = cap_aging(stages.clone(), 2);
        assert_eq!(hidden, 2);
        let mut kept: Vec<&str> = cap
            .iter()
            .flat_map(|g| g.points.iter().map(|p| p.id.as_str()))
            .collect();
        kept.sort();
        assert_eq!(kept, ["a", "b"]);
        assert_eq!(cap_aging(stages, 10).1, 0);
        let text = aging_text(&cap, hidden);
        assert!(
            text.contains("4 open items. Oldest is a in Ready for 9h."),
            "{text}"
        );
        assert!(text.contains("2 youngest are not drawn"));
        assert!(aging_text(&[], 0).contains("no open item has a recorded stage entry"));
    }

    #[test]
    fn the_flow_reads_a_plain_answer_and_says_so_when_there_is_none() {
        let f = cumulative_flow(
            r#"{"partial":true,"per_day":[{"end_ms":1,"counts":{"ready":2,"triage":1}},{"end_ms":2,"counts":{"ready":5,"triage":1,"held":1}}]}"#,
        )
        .unwrap();
        assert_eq!(f.days.iter().map(|d| d.total).collect::<Vec<_>>(), [3, 7]);
        assert_eq!(
            flow_text(Some(&f)),
            "Open items at 24 h steps over the last 2 days: 3 at the start, 7 now, up 4. Ready moved most, up 3. The earliest days may undercount."
        );
        assert_eq!(cumulative_flow("nope"), None);
        assert_eq!(cumulative_flow("{}"), None);
        assert_eq!(flow_text(None), "Cumulative flow: no history yet.");
    }
}
