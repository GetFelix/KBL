//! The figures Home draws, as SVG with sizes in attributes and colours from classes, so no
//! element needs a style attribute.

use dioxus::prelude::*;

use crate::logic::charts::{
    AgingStage, aging_text, count, count_ticks, duration_ticks, flow_text, swarm, tick_label,
};
use crate::logic::metrics::{AgeTone, dur};
use crate::logic::plain::plain;
use crate::logic::plural;
use crate::model::{CumulativeFlow, FlowDay};

/// One slice of the donut: a series number (1 to 6), its name and its count.
#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub series: u8,
    pub label: String,
    pub n: usize,
}

const R: f64 = 52.0;
/// The space between slices, along the ring.
const GAP: f64 = 2.0;

/// Where each slice starts and how long it is along the ring, gaps taken out of each slice.
pub fn donut_arcs(slices: &[Slice]) -> Vec<(f64, f64)> {
    let ring = 2.0 * std::f64::consts::PI * R;
    let total: usize = slices.iter().map(|s| s.n).sum();
    let shown = slices.iter().filter(|s| s.n > 0).count();
    let mut at = 0.0;
    slices
        .iter()
        .map(|s| {
            let len = if total == 0 {
                0.0
            } else {
                ring * s.n as f64 / total as f64
            };
            let arc = (at, if shown > 1 { (len - GAP).max(0.0) } else { len });
            at += len;
            arc
        })
        .collect()
}

#[component]
pub fn Donut(slices: Vec<Slice>, label: String) -> Element {
    let ring = 2.0 * std::f64::consts::PI * R;
    let total: usize = slices.iter().map(|s| s.n).sum();
    let arcs = donut_arcs(&slices);
    let aria = slices
        .iter()
        .map(|s| format!("{} {}", s.label, s.n))
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        div { class: "donut",
            svg { view_box: "0 0 140 140", width: "150", height: "150", role: "img", "aria-label": "{aria}",
                circle { cx: "70", cy: "70", r: "{R}", fill: "none", stroke_width: "14", class: "track" }
                g { fill: "none", stroke_width: "14", transform: "rotate(-90 70 70)",
                    for (s , (start , len)) in slices.iter().zip(arcs) {
                        if s.n > 0 {
                            circle {
                                key: "{s.series}",
                                class: "seg s{s.series}",
                                cx: "70",
                                cy: "70",
                                r: "{R}",
                                stroke_dasharray: "{len:.2} {ring - len:.2}",
                                stroke_dashoffset: "{-start:.2}",
                            }
                        }
                    }
                }
                text { x: "70", y: "64", text_anchor: "middle", "{label}" }
                text { x: "70", y: "88", text_anchor: "middle", class: "figure", "{total}" }
            }
            div { class: "donut-legend",
                for s in slices.iter() {
                    span { key: "{s.series}",
                        i { class: "ring s{s.series}", aria_hidden: "true" }
                        "{s.label} {s.n}"
                    }
                }
            }
        }
    }
}

/// A point on the gauge's circle, `deg` clockwise from three o'clock.
fn at(deg: f64) -> (f64, f64) {
    let (cx, cy, r) = (80.0, 70.0, 60.0);
    let a = deg.to_radians();
    (cx + r * a.cos(), cy + r * a.sin())
}

/// The gauge's arc from its start to `share` of its 240 degrees.
pub fn gauge_path(share: f64) -> String {
    let start = 150.0;
    let sweep = 240.0 * share.clamp(0.0, 1.0);
    let (x0, y0) = at(start);
    let (x1, y1) = at(start + sweep);
    let large = u8::from(sweep > 180.0);
    format!("M {x0:.1} {y0:.1} A 60 60 0 {large} 1 {x1:.1} {y1:.1}")
}

/// `good` of `total` as a 240 degree arc, the share in the middle.
#[component]
pub fn Gauge(good: usize, total: usize, aria: String) -> Element {
    let share = if total == 0 {
        0.0
    } else {
        good as f64 / total as f64
    };
    let percent = (share * 100.0).round() as u32;
    rsx! {
        svg { view_box: "0 0 160 114", width: "100%", height: "130", role: "img", "aria-label": "{aria}",
            path { d: gauge_path(1.0), fill: "none", class: "track", stroke_width: "12", stroke_linecap: "round" }
            if good > 0 {
                path { d: gauge_path(share), fill: "none", class: "arc-ok", stroke_width: "12", stroke_linecap: "round" }
            }
            text { x: "80", y: "78", text_anchor: "middle", class: "figure", "{percent}%" }
        }
    }
}

/// One stage's oldest item against the stage's p85: a track for the p85, a fill for the age,
/// red once it is past. Without history the bar is the track alone.
#[component]
pub fn AgeBar(fill: Option<f64>, past: bool, p50: Option<f64>) -> Element {
    let w = fill.map_or(0.0, |f| (f * 100.0).max(2.0));
    rsx! {
        svg { view_box: "0 0 100 10", width: "100%", height: "10", preserve_aspect_ratio: "none", "aria-hidden": "true",
            rect { class: "bar-track", x: "0", y: "0", width: "100", height: "10", rx: "5" }
            if fill.is_some() {
                rect { class: "bar-fill", "data-tone": if past { Some("bad") } else { None }, x: "0", y: "0", width: "{w:.1}", height: "10", rx: "5" }
            }
            if let Some(p) = p50 {
                line { class: "bar-p50", x1: "{p * 100.0:.1}", x2: "{p * 100.0:.1}", y1: "0", y2: "10", stroke_width: "1", vector_effect: "non-scaling-stroke" }
            }
        }
    }
}

/// The horizontal bar gradient, once per page: the language's grad-bar turned on its side.
#[component]
pub fn BarGradient() -> Element {
    rsx! {
        svg { width: "0", height: "0", "aria-hidden": "true", "focusable": "false", class: "defs",
            defs {
                linearGradient { id: "grad-bar-h", x1: "0", y1: "0", x2: "1", y2: "0",
                    stop { offset: "0", class: "g0" }
                    stop { offset: "1", class: "g1" }
                }
            }
        }
    }
}

/// The colour series each stage takes on Home, the same as the donut's: proposed and blocked
/// share "Other", so one colour means one thing across the page.
pub fn stage_series(stage: &str) -> u8 {
    match stage {
        "triage" => 1,
        "ready" => 2,
        "held" => 3,
        "in_review" => 4,
        "needs_you" => 5,
        _ => 6,
    }
}

const AGE_W: f64 = 720.0;
const AGE_H: f64 = 260.0;
const AGE_LEFT: f64 = 44.0;
const AGE_TOP: f64 = 12.0;
const AGE_BOTTOM: f64 = 44.0;
/// Dot diameter.
const AGE_DOT: f64 = 9.0;

/// The mark for one item: a circle within the stage's usual time, a triangle past its p50, a
/// diamond past its p85, a hollow circle when the stage has no history. Shape carries the
/// meaning, so it does not rest on colour.
fn dot_path(x: f64, y: f64, tone: Option<AgeTone>) -> Option<String> {
    match tone {
        Some(AgeTone::P85) => Some(format!(
            "M{x:.1} {:.1} L{:.1} {y:.1} L{x:.1} {:.1} L{:.1} {y:.1} Z",
            y - 5.5,
            x + 5.5,
            y + 5.5,
            x - 5.5
        )),
        Some(AgeTone::P50) => Some(format!(
            "M{x:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} Z",
            y - 5.5,
            x + 5.0,
            y + 4.0,
            x - 5.0,
            y + 4.0
        )),
        None => None,
    }
}

/// Aging work in progress: each open item by stage, higher is older, with the stage's own p50
/// and p85 drawn once it has history. Heights are linear in age; nothing is smoothed.
#[component]
pub fn AgingChart(stages: Vec<AgingStage>, hidden: usize) -> Element {
    let label = aging_text(&stages, hidden);
    let top_age = stages
        .iter()
        .flat_map(|g| g.points.iter().map(|p| p.age).chain(g.base.map(|b| b.p85)))
        .fold(0.0, f64::max);
    let ticks = duration_ticks(top_age);
    let top = *ticks.last().unwrap_or(&1.0);
    let plot_h = AGE_H - AGE_TOP - AGE_BOTTOM;
    let y = move |age: f64| (AGE_TOP + plot_h - (age.min(top) / top) * plot_h).round();
    let cw = (AGE_W - AGE_LEFT) / stages.len().max(1) as f64;
    let slots = ((cw / 2.0 - 8.0) / AGE_DOT).floor().max(0.0) as i64;
    rsx! {
        div { class: "chart-scroll",
            svg { view_box: "0 0 {AGE_W} {AGE_H}", width: "100%", role: "img", "aria-label": "{label}", class: "age-chart",
                for t in ticks.iter().copied() {
                    g { key: "t{t}",
                        line { class: "grid-line", x1: "{AGE_LEFT}", x2: "{AGE_W}", y1: "{y(t)}", y2: "{y(t)}" }
                        text { x: "{AGE_LEFT - 6.0}", y: "{y(t) + 4.0}", text_anchor: "end", "{tick_label(t)}" }
                    }
                }
                for (col , g) in stages.iter().enumerate() {
                    {
                        let x0 = AGE_LEFT + col as f64 * cw;
                        let cx = (x0 + cw / 2.0).round();
                        let ys: Vec<f64> = g.points.iter().map(|p| y(p.age)).collect();
                        let offsets = swarm(&ys, AGE_DOT, slots);
                        let known = g.base.is_some();
                        rsx! {
                            g { key: "{g.stage}", class: "s{stage_series(g.stage)}",
                                text { x: "{cx}", y: "{AGE_H - AGE_BOTTOM + 18.0}", text_anchor: "middle", class: "axis-label", "{g.label}" }
                                text { x: "{cx}", y: "{AGE_H - AGE_BOTTOM + 34.0}", text_anchor: "middle", "{plural(g.points.len(), \"item\", \"items\")}" }
                                if let Some(b) = g.base {
                                    for (name , v , labelled) in [
                                        // Two lines closer than a line of text keep only the p85's label.
                                        ("p50", b.p50, (y(b.p50) - y(b.p85)).abs() >= 12.0),
                                        ("p85", b.p85, true),
                                    ]
                                    {
                                        g { key: "{name}",
                                            line { class: "age-line {name}", x1: "{(x0 + 4.0).round()}", x2: "{(x0 + cw - 4.0).round()}", y1: "{y(v)}", y2: "{y(v)}" }
                                            if labelled {
                                                text { x: "{(x0 + cw - 5.0).round()}", y: "{y(v) - 3.0}", text_anchor: "end", class: "age-line-label", "{name} {dur(v)}" }
                                            }
                                        }
                                    }
                                }
                                for (p , dx) in g.points.iter().zip(offsets) {
                                    {
                                        let px = cx + dx as f64 * AGE_DOT;
                                        let py = y(p.age);
                                        let tone = match (p.tone, known) {
                                            (Some(t), _) => t.name(),
                                            (None, true) => "ok",
                                            (None, false) => "none",
                                        };
                                        let what = format!(
                                            "{} {}, {} in {}{}{}",
                                            plain(&p.lead),
                                            plain(&p.title),
                                            dur(p.age),
                                            g.label,
                                            p.tone.map(|t| format!(", past {}", t.name())).unwrap_or_default(),
                                            if known { "" } else { ", no history for this stage yet" }
                                        );
                                        rsx! {
                                            g { key: "{p.id}", class: "pt", "data-tone": tone,
                                                title { "{what}" }
                                                if let Some(d) = dot_path(px, py, p.tone) {
                                                    path { d }
                                                } else {
                                                    circle { cx: "{px}", cy: "{py}", r: "4" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The stacked bands of the cumulative flow, bottom first: furthest along at the bottom, with
/// proposed and blocked together as "Other" on top, as the donut groups them.
pub const FLOW_STACK: [(&str, &[&str]); 6] = [
    ("In review", &["in_review"]),
    ("Working", &["held"]),
    ("Ready", &["ready"]),
    ("Needs you", &["needs_you"]),
    ("Triage", &["triage"]),
    ("Other", &["proposed", "blocked"]),
];

fn band_count(d: &FlowDay, stages: &[&str]) -> u32 {
    stages.iter().map(|s| count(d, s)).sum()
}

const FLOW_W: f64 = 460.0;
const FLOW_H: f64 = 200.0;
const FLOW_LEFT: f64 = 34.0;
const FLOW_TOP: f64 = 8.0;
const FLOW_BOTTOM: f64 = 24.0;

/// Open items per stage at the end of each day, stacked; the right bar is now. Counts are what
/// the log says, with no smoothing.
#[component]
pub fn FlowChart(flow: CumulativeFlow) -> Element {
    let label = flow_text(Some(&flow));
    let n = flow.days.len().max(1);
    let max = flow.days.iter().map(|d| d.total).max().unwrap_or(0).max(1);
    let ticks = count_ticks(max as f64);
    let axis_top = *ticks.last().unwrap_or(&1.0);
    let plot_h = FLOW_H - FLOW_BOTTOM - FLOW_TOP;
    let base_y = FLOW_H - FLOW_BOTTOM;
    let y_at = move |v: f64| (base_y - (v / axis_top) * plot_h).round();
    let slot = (FLOW_W - FLOW_LEFT - 4.0) / n as f64;
    let bar = (slot * 0.62).clamp(4.0, 28.0);
    rsx! {
        svg { view_box: "0 0 {FLOW_W} {FLOW_H}", width: "100%", role: "img", "aria-label": "{label}", class: "flow-chart",
            for t in ticks.iter().copied() {
                g { key: "t{t}",
                    line { class: "grid-line", x1: "{FLOW_LEFT}", x2: "{FLOW_W}", y1: "{y_at(t)}", y2: "{y_at(t)}" }
                    text { x: "{FLOW_LEFT - 6.0}", y: "{y_at(t) + 4.0}", text_anchor: "end", "{t}" }
                }
            }
            for (i , d) in flow.days.iter().enumerate() {
                {
                    let x = FLOW_LEFT + i as f64 * slot + (slot - bar) / 2.0;
                    let when = if i == n - 1 { "now".to_string() } else { format!("{} h before now", (n - 1 - i) * 24) };
                    let mut at = 0.0;
                    let segs: Vec<(usize, &str, u32, f64, f64)> = FLOW_STACK
                        .iter()
                        .enumerate()
                        .filter_map(|(k, (name, stages))| {
                            let c = band_count(d, stages);
                            if c == 0 {
                                return None;
                            }
                            let h = c as f64 / axis_top * plot_h;
                            let top = base_y - at - h;
                            at += h;
                            Some((k, *name, c, top, h))
                        })
                        .collect();
                    rsx! {
                        g { key: "{i}",
                            for (k , name , c , top , h) in segs {
                                rect {
                                    key: "{k}",
                                    class: "band s{band_series(k)}",
                                    x: "{x:.1}",
                                    y: "{top + 0.5:.1}",
                                    width: "{bar:.1}",
                                    height: "{(h - 1.0).max(1.0):.1}",
                                    rx: "2",
                                    title { "{name}: {c} open {when}" }
                                }
                            }
                        }
                    }
                }
            }
            text { x: "{FLOW_LEFT}", y: "{FLOW_H - 6.0}", "{n - 1} days before" }
            text { x: "{FLOW_W - 4.0}", y: "{FLOW_H - 6.0}", text_anchor: "end", "now" }
        }
    }
}

/// The series of each band in `FLOW_STACK`, the same as the donut's for that stage.
pub fn band_series(k: usize) -> u8 {
    stage_series(FLOW_STACK[k].1[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_share_the_ring_with_a_gap_between() {
        let s = |series, n| Slice {
            series,
            label: String::new(),
            n,
        };
        let arcs = donut_arcs(&[s(1, 1), s(2, 0), s(3, 3)]);
        let ring = 2.0 * std::f64::consts::PI * R;
        assert!((arcs[0].1 - (ring / 4.0 - GAP)).abs() < 1e-9);
        assert_eq!(arcs[1].1, 0.0);
        assert!((arcs[2].0 - ring / 4.0).abs() < 1e-9);
        // A lone slice closes the ring.
        assert!((donut_arcs(&[s(1, 5)])[0].1 - ring).abs() < 1e-9);
    }

    #[test]
    fn every_stage_in_the_flow_stack_takes_the_donuts_colour() {
        let stacked: Vec<&str> = FLOW_STACK
            .iter()
            .flat_map(|(_, s)| s.iter().copied())
            .collect();
        let mut sorted = stacked.clone();
        sorted.sort();
        let mut bands = crate::logic::charts::FLOW_BANDS.to_vec();
        bands.sort();
        assert_eq!(sorted, bands, "every band is stacked once");
        assert_eq!(band_series(0), 4);
        assert_eq!(band_series(5), 6);
    }

    #[test]
    fn the_gauge_runs_240_degrees_from_lower_left() {
        assert_eq!(gauge_path(1.0), "M 28.0 100.0 A 60 60 0 1 1 132.0 100.0");
        assert_eq!(gauge_path(0.5), "M 28.0 100.0 A 60 60 0 0 1 80.0 10.0");
    }
}
