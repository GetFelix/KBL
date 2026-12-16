//! The figures Home draws, as SVG with sizes in attributes and colours from classes, so no
//! element needs a style attribute.

use dioxus::prelude::*;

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
    fn the_gauge_runs_240_degrees_from_lower_left() {
        assert_eq!(gauge_path(1.0), "M 28.0 100.0 A 60 60 0 1 1 132.0 100.0");
        assert_eq!(gauge_path(0.5), "M 28.0 100.0 A 60 60 0 0 1 80.0 10.0");
    }
}
