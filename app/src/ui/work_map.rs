//! The work map page: every open item on one graph, in lanes by feature and repo, and the same
//! items as rows. The fold lays it out (logic/work_map.rs reads it); this file draws it. On a
//! wide window the map is drawn and on a phone it is listed, unless the address picks one. The
//! drawing is SVG with classes and no style attribute, as everywhere else in the app.

use std::collections::BTreeSet;

use dioxus::prelude::*;

use super::Top;
use super::panel::ItemLink;
use crate::app::{self, Conn, Store};
use crate::logic::feature_graph::{geometry, plural};
use crate::logic::stages::stage_label;
use crate::logic::work_map::{
    Cell, FOCI, Focus, KINDS, LaneKind, LinkKind, MapMode, MapView, WorkMap, around, band_box,
    cell_classes, cell_lines, cell_x, cell_y, drawn, extent, link_classes, link_path, link_text,
    list_groups, node_text, row_links, shown, status_of, summary, tab_order,
};

const LEGEND: &str = "Each band is a feature, or a repo for work outside a feature. A solid arrow runs from what must finish first to what waits for it; a dashed one is already satisfied. A dotted line joins an item to the sub-tasks it was split into, an amber dashed line joins two items that change the same files, and a violet one marks a relation. Select an item to light up what it waits on, what waits on it and what else touches it.";

fn set(store: Store, change: impl FnOnce(&mut MapView)) {
    let mut v = store.map.peek().clone();
    change(&mut v);
    app::set_map(store, v);
}

fn node_dom(id: &str) -> String {
    format!("map-node-{id}")
}

/// The ids of the items in the project the page shows, or None when it shows every project.
fn scope(store: Store) -> Option<BTreeSet<String>> {
    store.project.read().as_ref()?;
    let snap = store.snap.read();
    Some(snap.as_ref()?.items.iter().map(|i| i.id.clone()).collect())
}

#[component]
pub fn Map() -> Element {
    let store: Store = use_context();
    let loading = matches!(*store.conn.read(), Conn::Loading { .. });
    let top = rsx! {
        Top {
            title: "Work map".to_string(),
            sub: "Every open item and what links it: what waits on what, what was split from what, and what changes the same files.".to_string(),
        }
    };
    let map = app::work_map(store).filter(|_| !loading);
    let Some(m) = map else {
        return rsx! {
            {top}
            section { class: "surface later",
                p { class: "title", "No map yet" }
                p { class: "note", "Still reading the history. The map appears when it is loaded." }
            }
        };
    };
    let v = store.map.read().clone();
    let scoped = scope(store);
    let keep = shown(&m, &v, scoped.as_ref());
    let line = summary(&m, &keep);
    let mode = v.mode;
    rsx! {
        {top}
        section { class: "surface graph work-map", aria_labelledby: "map-title",
            h2 { class: "title", id: "map-title", "How the work links up" }
            p { class: "note", "{line}" }
            Bar { m: m.clone(), v: v.clone() }
            p { class: "note graph-legend", "{LEGEND}" }
            if m.nodes.is_empty() {
                p { class: "empty", "Nothing is open, so there is nothing to link." }
            } else {
                match mode {
                    MapMode::Graph => rsx! { Drawing { m: m.clone(), v: v.clone() } },
                    MapMode::List => rsx! { List { m: m.clone(), v: v.clone() } },
                    MapMode::Auto => rsx! {
                        div { class: "map-wide", Drawing { m: m.clone(), v: v.clone() } }
                        div { class: "map-narrow", List { m: m.clone(), v: v.clone() } }
                    },
                }
            }
        }
    }
}

#[component]
fn Bar(m: WorkMap, v: MapView) -> Element {
    let store: Store = use_context();
    let mode = move |want: MapMode, label: &'static str| {
        let on = v.mode == want;
        rsx! {
            button {
                class: "btn small",
                r#type: "button",
                "aria-pressed": if on { "true" } else { "false" },
                onclick: move |_| set(store, |x| x.mode = if on { MapMode::Auto } else { want }),
                "{label}"
            }
        }
    };
    let lane = v.lane.clone().unwrap_or_default();
    let focus = v.focus.key();
    let filtered = v.filtered() || !v.hidden.is_empty();
    rsx! {
        div { class: "graph-bar",
            span { class: "graph-modes", role: "group", aria_label: "Show as",
                {mode(MapMode::Graph, "Map")}
                {mode(MapMode::List, "List")}
            }
            label { class: "select",
                "Lane "
                select {
                    value: "{lane}",
                    onchange: move |e| {
                        let l = e.value();
                        set(store, |x| x.lane = (!l.is_empty()).then_some(l));
                    },
                    option { value: "", "Every lane" }
                    for l in m.lanes.iter() {
                        option { key: "{l.key}", value: "{l.key}",
                            {match l.kind {
                                LaneKind::Feature => format!("Feature: {} ({})", l.label, l.items),
                                _ => format!("{} ({})", l.label, l.items),
                            }}
                        }
                    }
                }
            }
            label { class: "select",
                "Show "
                select {
                    value: "{focus}",
                    onchange: move |e| {
                        let f = Focus::from_key(&e.value()).unwrap_or_default();
                        set(store, |x| x.focus = f);
                    },
                    for f in FOCI {
                        option { key: "{f.key()}", value: "{f.key()}", "{f.label()}" }
                    }
                }
            }
            span { class: "map-kinds", role: "group", aria_label: "Links drawn",
                for k in KINDS {
                    label { key: "{k.key()}", class: "choice map-kind k-{k.key()}",
                        input {
                            r#type: "checkbox",
                            checked: !v.hidden.contains(&k),
                            onchange: move |e| {
                                let on = e.checked();
                                set(store, |x| {
                                    if on {
                                        x.hidden.remove(&k);
                                    } else {
                                        x.hidden.insert(k);
                                    }
                                });
                            },
                        }
                        span { class: "map-swatch", aria_hidden: "true" }
                        " {k.label()}"
                    }
                }
            }
            if filtered {
                button {
                    class: "btn small ghost",
                    r#type: "button",
                    onclick: move |_| set(store, |x| {
                        x.lane = None;
                        x.focus = Focus::All;
                        x.hidden.clear();
                    }),
                    "Clear filters"
                }
            }
        }
    }
}

#[component]
fn Drawing(m: WorkMap, v: MapView) -> Element {
    let store: Store = use_context();
    let scoped = scope(store);
    let keep = shown(&m, &v, scoped.as_ref());
    let mut opened = use_signal(BTreeSet::<String>::new);
    let d = drawn(&m, &keep, &v.hidden, &opened.read());
    let (w, h) = extent(&d);
    let near = v.node.as_deref().map(|n| around(&m, n)).unwrap_or_default();
    let at = |id: &str| d.cells.iter().find(|c| c.node.id == id);
    let paths: Vec<(String, String, String, String, bool)> = d
        .links
        .iter()
        .filter_map(|l| {
            Some((
                format!("{}:{}>{}", l.kind.key(), l.from, l.to),
                link_path(at(&l.from)?, at(&l.to)?),
                link_classes(l, &near),
                link_text(l),
                l.kind == LinkKind::Waits,
            ))
        })
        .collect();
    let bands: Vec<(String, f64, f64, String, String, Option<String>)> = d
        .bands
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let (top, height) = band_box(b, i as u32);
            let kind = match b.lane.kind {
                LaneKind::Feature => "Feature",
                LaneKind::Repo => "Repo",
                LaneKind::Other => "",
            };
            let count = if b.shown == b.lane.items {
                plural(b.shown, "item")
            } else {
                format!("{} of {}", b.shown, b.lane.items)
            };
            let sub = if kind.is_empty() {
                count
            } else {
                format!("{kind} · {count}")
            };
            (
                b.lane.key.clone(),
                top,
                height,
                crate::logic::feature_graph::clip(&b.lane.label, 22),
                sub,
                b.lane.feature.clone(),
            )
        })
        .collect();
    let cells: Vec<Cell> = tab_order(&d.cells).into_iter().cloned().collect();
    let sel = v
        .node
        .as_deref()
        .and_then(|n| m.nodes.iter().find(|x| x.id == n))
        .cloned();
    rsx! {
        div {
            class: "graph-scroll map-scroll",
            id: "map-scroll",
            tabindex: "0",
            role: "group",
            aria_label: "Work map. Tab visits each item lane by lane; Enter opens it.",
            svg {
                class: "graph-canvas map-canvas",
                width: "{w.round()}",
                height: "{h.round()}",
                view_box: "0 0 {w} {h}",
                role: "presentation",
                defs {
                    marker {
                        id: "map-arrow",
                        view_box: "0 0 10 10",
                        ref_x: "9",
                        ref_y: "5",
                        marker_width: "8",
                        marker_height: "8",
                        orient: "auto-start-reverse",
                        path { d: "M0 0L10 5L0 10z", class: "arrowhead" }
                    }
                }
                for (i, (key, top, height, label, sub, feature)) in bands.into_iter().enumerate() {
                    g { key: "{key}", class: if i % 2 == 0 { "mlane" } else { "mlane alt" },
                        rect { class: "mlane-band", x: "0", y: "{top}", width: "{w}", height: "{height}" }
                        rect { class: "mlane-edge", x: "0", y: "{top}", width: "3", height: "{height}" }
                        text { class: "mlane-label", x: "14", y: "{top + 24.0}", "{label}" }
                        text { class: "mlane-sub", x: "14", y: "{top + 42.0}", "{sub}" }
                        if let Some(f) = feature {
                            text {
                                class: "mlane-open",
                                x: "14",
                                y: "{top + 62.0}",
                                tabindex: "0",
                                role: "link",
                                onclick: {
                                    let f = f.clone();
                                    move |_| app::open_feature(store, Some(f.clone()))
                                },
                                onkeydown: move |e: KeyboardEvent| {
                                    if e.key() == Key::Enter {
                                        app::open_feature(store, Some(f.clone()));
                                    }
                                },
                                "Open feature →"
                            }
                        }
                    }
                }
                for (key, path, class, title, arrow) in paths {
                    path {
                        key: "{key}",
                        d: "{path}",
                        class: "{class}",
                        fill: "none",
                        marker_end: if arrow { "url(#map-arrow)" } else { "" },
                        title { "{title}" }
                    }
                }
                for c in cells.iter().filter(|c| c.folded > 0).cloned() {
                    FoldBox {
                        key: "{c.node.id}",
                        dim: v.node.is_some(),
                        cell: c.clone(),
                        onopen: move |lane: String| {
                            opened.with_mut(|o| {
                                o.insert(lane);
                            });
                        },
                    }
                }
                for c in cells.into_iter().filter(|c| c.folded == 0) {
                    MapBox {
                        key: "{c.node.id}",
                        class: cell_classes(&c.node, &v, &near),
                        label: node_text(&m, &c.node),
                        pressed: v.node.as_deref() == Some(c.node.id.as_str()),
                        cell: c.clone(),
                    }
                }
            }
        }
        p { class: "graph-detail", aria_live: "polite",
            match sel {
                Some(n) => {
                    let stage = n.stage.as_deref().map(|s| format!(" ({})", stage_label(s))).unwrap_or_default();
                    let links = row_links(&m, &n);
                    let links = if links.is_empty() { String::new() } else { format!(": {links}") };
                    rsx! {
                        strong { "{n.id}" }
                        span { dir: "auto", " {n.title}" }
                        " {status_of(&n).label()}{stage}{links} "
                        ItemLink { id: n.id.clone(), label: "Open item".to_string() }
                        if let Some(repo) = n.repo.clone() {
                            " "
                            button {
                                class: "btn small link-like",
                                r#type: "button",
                                onclick: {
                                    let item = n.id.clone();
                                    move |_| app::show_arch(store, crate::logic::arch::ArchView {
                                        repo: Some(repo.clone()),
                                        item: Some(item.clone()),
                                        ..Default::default()
                                    })
                                },
                                "Where it fits"
                            }
                        }
                    }
                }
                None => rsx! { span { class: "note", "Select an item to see how it links to the rest. Double-click or press Enter to open it." } },
            }
        }
    }
}

#[component]
fn MapBox(cell: Cell, class: String, label: String, pressed: bool) -> Element {
    let store: Store = use_context();
    let (l1, l2) = cell_lines(&cell.node);
    let id = cell.node.id.clone();
    let pick = id.clone();
    let open = id.clone();
    let key_open = id.clone();
    rsx! {
        g {
            class: "{class}",
            id: node_dom(&id),
            tabindex: "0",
            role: "button",
            "aria-label": "{label}",
            "aria-pressed": if pressed { "true" } else { "false" },
            transform: "translate({cell_x(cell.col)} {cell_y(cell.row, cell.band)})",
            onclick: move |_| {
                let id = pick.clone();
                set(store, |x| x.node = if x.node.as_deref() == Some(id.as_str()) { None } else { Some(id) });
            },
            ondoubleclick: move |_| app::open_item(store, Some(open.clone())),
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Enter {
                    e.prevent_default();
                    app::open_item(store, Some(key_open.clone()));
                } else if e.key().to_string() == " " {
                    e.prevent_default();
                    let id = key_open.clone();
                    set(store, |x| x.node = Some(id));
                }
            },
            rect { class: "gbox", width: "{geometry::W}", height: "{geometry::H}", rx: "6" }
            text { class: "gline1", x: "10", y: "20", "{l1}" }
            text { class: "gline2", x: "10", y: "38", "{l2}" }
            title { "{label}" }
        }
    }
}

/// One box for a lane's items with no link; pressing it shows them one by one.
#[component]
fn FoldBox(cell: Cell, dim: bool, onopen: EventHandler<String>) -> Element {
    let lane = cell.node.id.clone();
    let key_lane = lane.clone();
    let label = format!(
        "{}. Press Enter to show them.",
        plural(cell.folded, "item with no link")
    );
    rsx! {
        g {
            class: if dim { "gnode folded dim" } else { "gnode folded" },
            tabindex: "0",
            role: "button",
            "aria-expanded": "false",
            "aria-label": "{label}",
            transform: "translate({cell_x(cell.col)} {cell_y(cell.row, cell.band)})",
            onclick: move |_| onopen.call(lane.clone()),
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Enter || e.key().to_string() == " " {
                    e.prevent_default();
                    onopen.call(key_lane.clone());
                }
            },
            rect { class: "gbox", width: "{geometry::W}", height: "{geometry::H}", rx: "6" }
            text { class: "gline1", x: "10", y: "20", "+ {cell.node.title}" }
            text { class: "gline2", x: "10", y: "38", "Select to show them" }
            title { "{label}" }
        }
    }
}

/// A list row: the item, its status words and how it links to the rest.
type ListRow = (crate::logic::work_map::MapNode, String, String);

#[component]
fn List(m: WorkMap, v: MapView) -> Element {
    let store: Store = use_context();
    let scoped = scope(store);
    let keep = shown(&m, &v, scoped.as_ref());
    let groups: Vec<(String, String, Vec<ListRow>)> = list_groups(&keep)
        .into_iter()
        .map(|(g, rows)| {
            let rows = rows
                .into_iter()
                .map(|n| {
                    let lane = m
                        .lanes
                        .get(n.lane as usize)
                        .map(|l| l.label.clone())
                        .unwrap_or_default();
                    (n.clone(), lane, row_links(&m, n))
                })
                .collect();
            (g.key().to_string(), g.label().to_string(), rows)
        })
        .collect();
    rsx! {
        div { class: "graph-list map-list",
            if groups.is_empty() {
                p { class: "empty", "No item matches the filters." }
            }
            for (key, label, rows) in groups {
                section { key: "{key}", class: "graph-group", aria_labelledby: "map-group-{key}",
                    h3 { class: "graph-group-title", id: "map-group-{key}",
                        "{label} "
                        span { class: "count", "{rows.len()}" }
                    }
                    ul { class: "graph-rows",
                        for (n, lane, links) in rows {
                            MapRow { key: "{n.id}", n, lane, links }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn MapRow(n: crate::logic::work_map::MapNode, lane: String, links: String) -> Element {
    let st = status_of(&n);
    let class = format!("graph-row map-row s-{}", st.key().replace('_', "-"));
    rsx! {
        li { class: "{class}",
            span { class: "graph-status",
                span { aria_hidden: "true", "{st.glyph()}" }
                " {st.label()}"
            }
            " "
            ItemLink { id: n.id.clone() }
            span { dir: "auto", " {n.title}" }
            span { class: "map-row-lane", " {lane}" }
            if let Some(h) = n.holder.as_ref() {
                span { class: "note", " \u{b7} held by {h}" }
            }
            if !links.is_empty() {
                span { class: "note map-row-links", " \u{b7} {links}" }
            }
            if n.cycle {
                span { class: "stale-label", " \u{b7} on a cycle" }
            }
        }
    }
}
