//! The dependency graph tab of a feature: the same structure drawn as a layered graph and
//! listed as rows, so the two cannot disagree. The fold lays it out (logic/feature_graph.rs
//! reads it); this file only draws it and moves focus. The drawing is SVG with classes and no
//! style attribute, as everywhere else in the app.

use std::collections::BTreeSet;

use dioxus::prelude::*;

use crate::app::{self, Store};
use crate::logic::feature_graph::{
    Arrow, Cell, EdgeKind, FeatureGraph, FeatureTab, GraphMode, GraphStatus, GraphView,
    cell_classes, cell_label, cell_lines, cell_x, cell_y, chain_of, drawn, edge_classes, edge_path,
    edge_title, extent, fit_zoom, geometry, graph_tab_label, list_groups, neighbour, plural,
    ready_text, shown, status_of, statuses_in, summary, tab_order, wait_text, zoom_step,
};
use crate::logic::stages::stage_label;
use crate::logic::views::encode_feature;
use crate::net;

use super::feature_dialogs::Said;
use super::panel::ItemLink;

/// How far an arrow key pans the drawing when no item has the focus.
const PAN: i32 = 80;

const LEGEND: &str = "An arrow runs from what must finish first to what waits for it. A heavy outline marks the critical path. A box that says \"holds N\" keeps N open items from starting. A dashed arrow is a link already satisfied. Focus an item to highlight what must finish before it.";

/// The feature's tabs as links, so each has an address of its own; a plain click switches in
/// place.
#[component]
pub(super) fn FeatureTabs(id: String, items: usize) -> Element {
    let store: Store = use_context();
    let v = store.graph.read().clone();
    let tab = |which: FeatureTab, label: String| {
        let next = match which {
            FeatureTab::Graph => GraphView {
                tab: FeatureTab::Graph,
                ..v.clone()
            },
            FeatureTab::Artifacts => GraphView {
                tab: FeatureTab::Artifacts,
                ..GraphView::default()
            },
            FeatureTab::Overview => GraphView::default(),
        };
        let search = crate::logic::feature_graph::encode_graph(
            &encode_feature(&net::current_search(), Some(&id)),
            &next,
            Some(&id),
        );
        let current = v.tab == which;
        rsx! {
            a {
                class: "feature-tab",
                id: "feature-tab-{tab_key(which)}",
                href: "?{search}",
                aria_current: if current { "page" } else { "false" },
                onclick: move |e: MouseEvent| {
                    let m = e.modifiers();
                    if m.ctrl() || m.meta() || m.shift() {
                        return;
                    }
                    e.prevent_default();
                    app::set_graph(store, next.clone());
                },
                "{label}"
            }
        }
    };
    rsx! {
        nav { class: "feature-tabs", aria_label: "Feature sections",
            {tab(FeatureTab::Overview, "Overview".into())}
            {tab(FeatureTab::Graph, graph_tab_label(items))}
            {tab(FeatureTab::Artifacts, "Artifacts".into())}
        }
    }
}

fn tab_key(t: FeatureTab) -> &'static str {
    match t {
        FeatureTab::Overview => "overview",
        FeatureTab::Graph => "graph",
        FeatureTab::Artifacts => "artifacts",
    }
}

/// Moves the focus to the element with DOM id `dom`.
fn focus(dom: &str) {
    let dom = serde_json::to_string(dom).unwrap_or_default();
    document::eval(&format!(
        "document.getElementById({dom})?.focus({{preventScroll: false}});"
    ));
}

fn node_dom(id: &str) -> String {
    format!("gnode-{id}")
}

fn set(store: Store, change: impl FnOnce(&mut GraphView)) {
    let mut v = store.graph.peek().clone();
    change(&mut v);
    app::set_graph(store, v);
}

#[component]
pub(super) fn GraphTab(id: String) -> Element {
    let store: Store = use_context();
    let loading = matches!(
        *store.conn.read(),
        app::Conn::Loading { .. } | app::Conn::Setup
    );
    let v = store.graph.read().clone();
    let graph = app::feature_graph(store, &id);
    rsx! {
        section { class: "surface graph", aria_labelledby: "graph-title",
            h3 { class: "title", id: "graph-title", "Dependency graph" }
            match graph {
                Some(g) if g.id == id => rsx! { Graph { g, v } },
                _ => rsx! {
                    p { class: "empty",
                        if loading { "Reading the log." } else { "The log has no graph for this feature." }
                    }
                },
            }
        }
    }
}

#[component]
fn Graph(g: FeatureGraph, v: GraphView) -> Element {
    use_context_provider(|| Zoom(Signal::new(1.0)));
    let keep = shown(&g, &v);
    let line = summary(&g, &v, keep.len());
    rsx! {
        p { class: "note", "{line}" }
        Bar { g: g.clone(), v: v.clone() }
        p { class: "note graph-legend", "{LEGEND}" }
        match v.mode {
            GraphMode::Graph => rsx! { Drawing { g: g.clone(), v: v.clone() } },
            GraphMode::List => rsx! { List { g: g.clone(), v: v.clone() } },
        }
    }
}

/// The zoom the drawing is shown at, shared by the bar's buttons and the drawing's keys.
#[derive(Clone, Copy)]
struct Zoom(Signal<f64>);

fn say(text: String) {
    if let Some(Said(mut s)) = try_consume_context::<Said>() {
        s.set(text);
    }
}

fn set_zoom(mut zoom: Signal<f64>, z: f64, mut said: Option<Signal<String>>) {
    zoom.set(z);
    let text = format!("Zoom {} percent.", (z * 100.0).round());
    if let Some(s) = said.as_mut() {
        s.set(text);
    }
}

#[component]
fn Bar(g: FeatureGraph, v: GraphView) -> Element {
    let store: Store = use_context();
    let Zoom(zoom) = use_context();
    let said = try_consume_context::<Said>().map(|Said(s)| s);
    let statuses = statuses_in(&g);
    let size = {
        let d = drawn(&g, &shown(&g, &v), &BTreeSet::new());
        let cells: Vec<(u32, u32)> = d.nodes.iter().map(|c| (c.col, c.row)).collect();
        extent(&cells)
    };
    let mode = move |m: GraphMode, label: &'static str| {
        let on = v.mode == m;
        rsx! {
            button {
                r#type: "button",
                class: "btn small",
                aria_pressed: "{on}",
                onclick: move |_| set(store, |x| x.mode = m),
                "{label}"
            }
        }
    };
    let selected = v.status.map(|s| s.key()).unwrap_or("");
    rsx! {
        div { class: "graph-bar",
            span { class: "graph-modes", role: "group", aria_label: "Show as",
                {mode(GraphMode::Graph, "Graph")}
                {mode(GraphMode::List, "List")}
            }
            label { class: "select",
                span { "Status" }
                select {
                    id: "graph-status",
                    aria_label: "Filter by status",
                    onfocus: move |_| super::palette::typing(store, true),
                    onblur: move |_| super::palette::typing(store, false),
                    onchange: move |e| {
                        let s = GraphStatus::from_key(&e.value());
                        set(store, |x| x.status = s);
                    },
                    option { value: "", selected: selected.is_empty(), "Any status" }
                    for s in statuses {
                        option { key: "{s.key()}", value: "{s.key()}", selected: selected == s.key(), "{s.label()}" }
                    }
                }
            }
            label { class: "choice",
                input {
                    r#type: "checkbox",
                    checked: v.blocked,
                    onchange: move |e| set(store, |x| x.blocked = e.checked()),
                }
                "Blocked only"
            }
            label { class: "choice",
                input {
                    r#type: "checkbox",
                    checked: v.critical,
                    onchange: move |e| set(store, |x| x.critical = e.checked()),
                }
                "Critical path only"
            }
            if v.filtered() {
                button {
                    r#type: "button",
                    class: "btn small ghost",
                    onclick: move |_| set(store, |x| *x = x.unfiltered()),
                    "Clear filters"
                }
            }
            if v.mode == GraphMode::Graph {
                span { class: "graph-zoom", role: "group", aria_label: "Zoom",
                    button {
                        r#type: "button",
                        class: "btn small",
                        aria_label: "Zoom out",
                        onclick: move |_| set_zoom(zoom, zoom_step(*zoom.peek(), -1), said),
                        "\u{2212}"
                    }
                    button {
                        r#type: "button",
                        class: "btn small",
                        aria_label: "Zoom in",
                        onclick: move |_| set_zoom(zoom, zoom_step(*zoom.peek(), 1), said),
                        "+"
                    }
                    button {
                        r#type: "button",
                        class: "btn small",
                        onclick: move |_| set_zoom(zoom, 1.0, said),
                        "100%"
                    }
                    button {
                        r#type: "button",
                        class: "btn small",
                        onclick: move |_| {
                            spawn(async move {
                                let room: Option<(f64, f64)> = document::eval(
                                    "const e = document.getElementById('graph-scroll'); \
                                     return e ? [e.clientWidth, e.clientHeight] : null;",
                                )
                                .join()
                                .await
                                .ok()
                                .flatten();
                                if let Some(z) = room.and_then(|r| fit_zoom(size, r)) {
                                    set_zoom(zoom, z, said);
                                }
                            });
                        },
                        "Fit"
                    }
                }
            }
        }
    }
}

#[component]
fn Drawing(g: FeatureGraph, v: GraphView) -> Element {
    let store: Store = use_context();
    let Zoom(zoom) = use_context();
    let mut opened = use_signal(BTreeSet::<String>::new);
    let mut focused = use_signal(|| None::<String>);
    let keep = shown(&g, &v);
    let d = drawn(&g, &keep, &opened.read());
    let cells = tab_order(&d.nodes);
    let edges = d.edges.clone();
    let place: Vec<(u32, u32)> = cells.iter().map(|c| (c.col, c.row)).collect();
    let (w, h) = extent(&place);
    let z = *zoom.read();
    let chain = v
        .node
        .as_deref()
        .map(|n| chain_of(&g, n))
        .unwrap_or_default();
    let at = |id: &str| cells.iter().find(|c| c.id == id).map(|c| (c.col, c.row));
    let paths: Vec<(String, String, String, bool, String)> = edges
        .iter()
        .filter_map(|e| {
            Some((
                format!("{}>{}", e.from, e.to),
                edge_path(at(&e.from)?, at(&e.to)?),
                edge_classes(e, &chain),
                e.kind == EdgeKind::Derived,
                edge_title(e),
            ))
        })
        .collect();
    let mut expand = move |c: Cell| {
        let n = c.folded.len();
        let first = c.folded.first().cloned();
        opened.with_mut(|o| o.extend(c.folded.iter().cloned()));
        say(format!("Showing {}.", plural(n, "finished item")));
        if let Some(f) = first {
            focus(&node_dom(&f));
        }
    };
    let keys_cells = cells.clone();
    let keys_edges = edges.clone();
    let said = try_consume_context::<Said>().map(|Said(s)| s);
    let onkey = move |e: KeyboardEvent| {
        let m = e.modifiers();
        if m.ctrl() || m.meta() || m.alt() {
            return;
        }
        let key = e.key().to_string();
        let id = focused.peek().clone();
        match key.as_str() {
            "+" | "=" => {
                e.prevent_default();
                set_zoom(zoom, zoom_step(*zoom.peek(), 1), said);
            }
            "-" | "_" => {
                e.prevent_default();
                set_zoom(zoom, zoom_step(*zoom.peek(), -1), said);
            }
            "0" => {
                e.prevent_default();
                set_zoom(zoom, 1.0, said);
            }
            "Enter" | " " => {
                let Some(c) = id.and_then(|id| keys_cells.iter().find(|c| c.id == id).cloned())
                else {
                    return;
                };
                e.prevent_default();
                if c.node.is_some() {
                    app::open_item(store, Some(c.id));
                } else {
                    expand(c);
                }
            }
            k => {
                let Some(arrow) = Arrow::from_key(k) else {
                    return;
                };
                e.prevent_default();
                match id {
                    Some(id) => match neighbour(&keys_cells, &keys_edges, &id, arrow) {
                        Some(next) => focus(&node_dom(&next)),
                        None => say("Nothing further that way.".into()),
                    },
                    None => {
                        let (dx, dy) = match arrow {
                            Arrow::Left => (-PAN, 0),
                            Arrow::Right => (PAN, 0),
                            Arrow::Up => (0, -PAN),
                            Arrow::Down => (0, PAN),
                        };
                        document::eval(&format!(
                            "document.getElementById('graph-scroll')?.scrollBy({{left: {dx}, top: {dy}}});"
                        ));
                    }
                }
            }
        }
    };
    let sel = v
        .node
        .as_deref()
        .and_then(|n| g.nodes.iter().find(|x| x.id == n))
        .cloned();
    rsx! {
        div {
            class: "graph-scroll",
            id: "graph-scroll",
            tabindex: "0",
            role: "group",
            aria_label: "Dependency graph. Tab visits each item. Arrow keys move along links, plus and minus zoom, zero resets, Enter opens the item.",
            onfocus: move |_| focused.set(None),
            onkeydown: onkey,
            svg {
                class: "graph-canvas",
                width: "{(w * z).round()}",
                height: "{(h * z).round()}",
                view_box: "0 0 {w} {h}",
                role: "presentation",
                defs {
                    marker {
                        id: "graph-arrow",
                        view_box: "0 0 10 10",
                        ref_x: "9",
                        ref_y: "5",
                        marker_width: "8",
                        marker_height: "8",
                        orient: "auto-start-reverse",
                        path { d: "M0 0L10 5L0 10z", class: "arrowhead" }
                    }
                    marker {
                        id: "graph-derived",
                        view_box: "0 0 10 10",
                        ref_x: "5",
                        ref_y: "5",
                        marker_width: "6",
                        marker_height: "6",
                        circle { cx: "5", cy: "5", r: "4", class: "arrowhead" }
                    }
                }
                for (key, d, class, derived, title) in paths {
                    path {
                        key: "{key}",
                        d: "{d}",
                        class: "{class}",
                        fill: "none",
                        marker_end: "url(#graph-arrow)",
                        marker_start: if derived { "url(#graph-derived)" } else { "" },
                        title { "{title}" }
                    }
                }
                for c in cells.iter().cloned() {
                    GraphNode {
                        key: "{c.id}",
                        class: cell_classes(&c, &v, &chain),
                        pressed: v.node.as_deref() == Some(c.id.as_str()),
                        cell: c.clone(),
                        onfocus: move |id: String| {
                            focused.set(Some(id.clone()));
                            if store.graph.peek().node.as_deref() != Some(id.as_str()) {
                                set(store, |x| x.node = Some(id));
                            }
                        },
                        onexpand: move |c: Cell| expand(c),
                    }
                }
            }
        }
        p { class: "graph-detail", aria_live: "polite",
            match sel {
                Some(n) => {
                    let st = status_of(&n);
                    let stage = n.stage.as_deref().map(|s| format!(" ({})", stage_label(s))).unwrap_or_default();
                    let waits = wait_text(&n);
                    let waits = if waits.is_empty() { String::new() } else { format!(", {waits}") };
                    let holds = if n.holds > 0 { format!(", holds back {}", plural(n.holds as usize, "item")) } else { String::new() };
                    rsx! {
                        strong { "{n.id}" }
                        span { dir: "auto", " {n.title}" }
                        ": {st.label()}{stage}{waits}{holds} "
                        ItemLink { id: n.id.clone(), label: "Open item".to_string() }
                    }
                }
                None => {
                    let text = if d.omitted > 0 {
                        format!("{} left out of the drawing. The list form names every one.", plural(d.omitted as usize, "link"))
                    } else if keep.is_empty() {
                        "No item matches the filters.".to_string()
                    } else {
                        "Focus or click an item to see what holds it.".to_string()
                    };
                    rsx! { span { class: "note", "{text}" } }
                }
            }
        }
    }
}

#[component]
fn GraphNode(
    cell: Cell,
    class: String,
    pressed: bool,
    onfocus: EventHandler<String>,
    onexpand: EventHandler<Cell>,
) -> Element {
    let store: Store = use_context();
    let (l1, l2) = cell_lines(&cell);
    let label = cell_label(&cell);
    let id = cell.id.clone();
    let folded = cell.node.is_none();
    let click = cell.clone();
    let open = cell.id.clone();
    rsx! {
        g {
            class: "{class}",
            id: node_dom(&id),
            tabindex: "0",
            role: "button",
            "aria-label": "{label}",
            "aria-pressed": if folded { None } else { Some(if pressed { "true" } else { "false" }) },
            "aria-expanded": if folded { Some("false") } else { None },
            transform: "translate({cell_x(cell.col)} {cell_y(cell.row)})",
            onfocus: move |_| onfocus.call(id.clone()),
            onclick: move |_| {
                if click.node.is_none() {
                    onexpand.call(click.clone());
                } else {
                    focus(&node_dom(&click.id));
                }
            },
            ondoubleclick: move |_| {
                if !folded {
                    app::open_item(store, Some(open.clone()));
                }
            },
            rect { class: "gbox", width: "{geometry::W}", height: "{geometry::H}", rx: "6" }
            text { class: "gline1", x: "10", y: "20", "{l1}" }
            text { class: "gline2", x: "10", y: "38", "{l2}" }
            title { "{label}" }
        }
    }
}

/// A list row: the node and what the list says about it.
type Row = (crate::logic::feature_graph::GraphNode, String);

#[component]
fn List(g: FeatureGraph, v: GraphView) -> Element {
    let keep = shown(&g, &v);
    let groups: Vec<(String, String, Vec<Row>)> = list_groups(&g, &keep)
        .into_iter()
        .map(|grp| {
            let rows = grp
                .rows
                .iter()
                .map(|n| {
                    let why = if grp.key == crate::logic::feature_graph::GroupKey::Ready {
                        ready_text(&g, n)
                    } else {
                        wait_text(n)
                    };
                    ((*n).clone(), why)
                })
                .collect();
            (grp.key.key().to_string(), grp.key.label().to_string(), rows)
        })
        .collect();
    rsx! {
        div { class: "graph-list",
            if groups.is_empty() {
                p { class: "empty", "No item matches the filters." }
            }
            for (key, label, rows) in groups {
                section { key: "{key}", class: "graph-group", aria_labelledby: "graph-group-{key}",
                    h4 { class: "graph-group-title", id: "graph-group-{key}",
                        "{label} "
                        span { class: "count", "{rows.len()}" }
                    }
                    ul { class: "graph-rows",
                        for (n, why) in rows {
                            GraphRow { key: "{n.id}", ready: key == "ready", n, why }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn GraphRow(n: crate::logic::feature_graph::GraphNode, ready: bool, why: String) -> Element {
    let st = status_of(&n);
    let class = format!("graph-row s-{}", st.key().replace('_', "-"));
    rsx! {
        li { class: "{class}",
            span { class: "graph-status",
                span { aria_hidden: "true", "{st.glyph()}" }
                " {st.label()}"
            }
            " "
            ItemLink { id: n.id.clone() }
            span { dir: "auto", " {n.title}" }
            if let Some(h) = n.holder.as_ref().filter(|_| !ready) {
                span { class: "note", " \u{b7} held by {h}" }
            }
            if !why.is_empty() {
                span { class: "note", " \u{b7} {why}" }
            }
            if n.stale {
                span { class: "stale-label", " \u{b7} stale" }
            }
            if n.cycle {
                span { class: "stale-label", " \u{b7} on a cycle" }
            }
        }
    }
}
