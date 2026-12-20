//! The architecture map: a repo's `architecture/` files drawn one level at a time. The frame is
//! the element you are in and holds its parts, laid out so what uses sits left of what it uses;
//! what uses it from outside is on the left of the frame and what it uses on the right. Select a
//! box to see what it is and what it links to; open it to go one level down, and the trail above
//! climbs back. On a phone the same level is listed. The drawing is SVG with classes and no style
//! attribute, as everywhere else in the app.

use dioxus::prelude::*;

use super::Top;
use super::panel::ItemLink;
use crate::app::{self, Store};
use crate::logic::arch::heat::{self, Hot, Measure, Shown};
use crate::logic::arch::{
    ArchTree, ArchView, FRAME_TOP, Level, Part, Places, REREAD_WAITS_MS, Side, ask_may_have_landed,
    can_ask, code_href, kind_label, layout_around, level_of, link_text, links_of, near,
    parse_repos, parse_tree, part_lines, part_text, parts_holding, parts_word, pass_open,
    review_refusal, review_request, spot_reason, spots_of, station_line, summary, unplaced_reason,
    work_badge, work_in,
};
use crate::logic::feature_graph::geometry::{H, W};
use crate::logic::feature_graph::plural;
use crate::logic::stages::stage_label;
use crate::logic::work_map::MapMode;

const LEGEND: &str = "Point at a box or select it to draw what it uses and what uses it; Show all links draws every one. What uses this element stands left of the frame and what it uses right. A number on a box counts its open items. Open a box to see inside.";

fn set(store: Store, change: impl FnOnce(&mut ArchView)) {
    let mut v = store.arch.peek().clone();
    change(&mut v);
    app::set_arch(store, v);
}

/// Goes into element `id`, or to the top for None.
fn go(store: Store, id: Option<String>) {
    set(store, |x| {
        x.at = id.filter(|i| !i.is_empty());
        x.part = None;
    });
}

fn part_dom(id: &str) -> String {
    format!("arch-part-{}", id.replace(['/', ' '], "-"))
}

#[component]
pub fn ArchMap() -> Element {
    let store: Store = use_context();
    let mut again = use_signal(|| 0u32);
    // Asked again when the person signs in or the built-in log opens, not on every record read.
    let source = use_memo(move || {
        (
            store.tracker.read().is_some(),
            matches!(*store.conn.read(), crate::app::Conn::Fixture),
        )
    });
    let repos = use_resource(move || {
        let _ = source.read();
        let _ = again.read();
        async move { app::arch_read(store, None).await.map(|v| parse_repos(&v)) }
    });
    let picked = store.arch.read().repo.clone();
    let list = match &*repos.read() {
        Some(Ok(r)) => Some(Ok(r.clone())),
        Some(Err(e)) => Some(Err(e.clone())),
        None => None,
    };
    let repo = picked.or_else(|| {
        list.as_ref()
            .and_then(|l| l.as_ref().ok())
            .and_then(|l| l.first().map(|r| r.repo.clone()))
    });
    let top = rsx! {
        Top {
            title: "Architecture".to_string(),
            sub: "How the system is built, from its programs down to their types and methods, as the repo's architecture files describe it.".to_string(),
        }
    };
    let body = match (&list, &repo) {
        (None, _) => rsx! { p { class: "note", "Reading the tracker." } },
        (Some(Err(why)), _) => rsx! {
            p { class: "note", "{why}" }
            button { class: "btn small", r#type: "button", onclick: move |_| again += 1, "Try again" }
        },
        (Some(Ok(_)), None) => rsx! {
            p { class: "title", "No architecture files yet" }
            p { class: "note",
                "A repo gets a map once it has files under architecture/ on its default branch. docs/architecture.md describes the format, and kbl-tool arch check keeps them true to the code."
            }
        },
        (Some(Ok(l)), Some(r)) => rsx! {
            Repo { key: "{r}", repo: r.clone(), repos: l.iter().map(|x| x.repo.clone()).collect::<Vec<_>>() }
        },
    };
    rsx! {
        {top}
        section { class: "surface graph arch-map", aria_labelledby: "arch-title",
            {body}
        }
    }
}

/// One repo's map: its tree read once, then cut level by level as the address moves.
#[component]
fn Repo(repo: String, repos: Vec<String>) -> Element {
    let store: Store = use_context();
    let mut again = use_signal(|| 0u32);
    let mut asked = use_signal(|| false);
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let ask = use_callback(move |r: crate::logic::features::Request| {
        sending.set(true);
        said.set(None);
        spawn(async move {
            match app::feature_send(store, r).await {
                Ok(_) => {
                    asked.set(true);
                    said.set(Some(
                        "Asked. The pass is on the board and is named here once it opens.".into(),
                    ));
                    sending.set(false);
                    again += 1;
                    // The fold opens the pass a moment after the record lands.
                    for wait in REREAD_WAITS_MS {
                        crate::net::sleep(wait).await;
                        again += 1;
                    }
                    asked.set(false);
                    return;
                }
                Err((why, body)) => {
                    said.set(Some(review_refusal(body["why"].as_str(), &why)));
                    if ask_may_have_landed(&body) {
                        again += 1;
                    }
                }
            }
            sending.set(false);
        });
    });
    use_context_provider(|| AskState {
        asked,
        sending,
        said,
        ask,
    });
    let read_repo = repo.clone();
    let tree = use_resource(move || {
        let r = read_repo.clone();
        let _ = again.read();
        async move { app::arch_read(store, Some(r)).await.map(|v| parse_tree(&v)) }
    });
    let read = tree.read().clone();
    match read {
        None => rsx! { p { class: "note", "Reading {repo}'s architecture files." } },
        Some(Err(why)) => rsx! {
            p { class: "note", "{why}" }
            button { class: "btn small", r#type: "button", onclick: move |_| again += 1, "Try again" }
        },
        Some(Ok(t)) => rsx! { Tree { t, repos, reread: move |_| again += 1 } },
    }
}

#[component]
fn Tree(t: ArchTree, repos: Vec<String>, reread: EventHandler<()>) -> Element {
    let store: Store = use_context();
    // Every link drawn at once, for the whole picture; off, only the box in focus has lines.
    let all = use_signal(|| false);
    let v = store.arch.read().clone();
    let Some(text) = t.tree.clone() else {
        return rsx! {
            Bar { t: t.clone(), repos, v, level: None, all }
            StationRow { t: t.clone(), reread }
            p { class: "note", "The tracker has no architecture files for {t.repo} yet." }
            Problems { t }
        };
    };
    let level = level_of(&text, v.at.as_deref());
    // Before the log is read, or with a tree the fold can't read, the map shows no work.
    let places = app::arch_places(store, &t.repo, &text)
        .and_then(Result::ok)
        .unwrap_or_default();
    // With heat on, what came of the work merged in the window, per element.
    let hot: Option<Hot> = v
        .heat
        .and_then(|_| app::arch_hot(store, &t.repo, &text, v.window))
        .and_then(Result::ok);
    // Links open requests add that no person has covered, drawn apart and listed below.
    let waiting = store
        .snap
        .read()
        .as_ref()
        .map(|s| crate::logic::structure::waiting_in(&s.items, &t.repo))
        .unwrap_or_default();
    match level {
        Err(why) => rsx! {
            Bar { t: t.clone(), repos, v, level: None, all }
            StationRow { t: t.clone(), reread }
            p { class: "note", "{why} " }
            button { class: "btn small", r#type: "button", onclick: move |_| go(store, None), "Go to the top" }
        },
        Ok(level) => {
            let level = crate::logic::arch::for_target(&level, v.target);
            let line = summary(&level);
            let target_line = crate::logic::arch::target_line(&level);
            let mode = v.mode;
            rsx! {
                Bar { t: t.clone(), repos, v: v.clone(), level: Some(level.clone()), all }
                StationRow { t: t.clone(), reread }
                Crumbs { level: level.clone() }
                h2 { class: "title", id: "arch-title", "{kind_label(&level.at.kind)}: {level.at.name}" }
                p { class: "note", "{line}" }
                if let Some(t) = target_line {
                    p { class: "note arch-target-line", "{t}" }
                }
                if let Some(item) = v.item.clone() {
                    Focus { tree: text.clone(), places: places.clone(), item }
                }
                if let Some(a) = &level.about {
                    p { class: "arch-about", "{a}" }
                }
                if let (Some(m), Some(h)) = (v.heat, &hot) {
                    p { class: "note arch-heat-legend", "{heat::legend(m, v.window, h.followup_days)}" }
                    if h.moved > 0 || h.omitted > 0 {
                        p { class: "note",
                            if h.moved > 0 { "{plural(h.moved as usize, \"merged root\")} changed files no part holds now. " }
                            if h.omitted > 0 { "{h.omitted} older merges were left out." }
                        }
                    }
                } else if v.heat.is_some() {
                    p { class: "note arch-heat-legend", "Heat appears once the log is read." }
                }
                match mode {
                    MapMode::Graph => rsx! {
                        p { class: "note graph-legend", "{LEGEND}" }
                        Drawing { level: level.clone(), v: v.clone(), places: places.clone(), all: *all.read(), waiting: waiting.clone(), drift: t.drift.clone(), hot: hot.clone() }
                    },
                    MapMode::List => rsx! { List { level: level.clone(), places: places.clone(), heat: v.heat, hot: hot.clone() } },
                    MapMode::Auto => rsx! {
                        div { class: "map-wide",
                            p { class: "note graph-legend", "{LEGEND}" }
                            Drawing { level: level.clone(), v: v.clone(), places: places.clone(), all: *all.read(), waiting: waiting.clone(), drift: t.drift.clone(), hot: hot.clone() }
                        }
                        div { class: "map-narrow", List { level: level.clone(), places: places.clone(), heat: v.heat, hot: hot.clone() } }
                    },
                }
                if !waiting.is_empty() {
                    WaitingLinks { waiting }
                }
                Detail { level, v, places: places.clone(), t: t.clone(), hot }
                NotPlaced { places }
                Problems { t }
            }
        }
    }
}

#[component]
fn Bar(
    t: ArchTree,
    repos: Vec<String>,
    v: ArchView,
    level: Option<Level>,
    mut all: Signal<bool>,
) -> Element {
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
    let commit = t
        .commit
        .as_deref()
        .map(|c| format!("Read at {}", &c[..c.len().min(7)]));
    rsx! {
        div { class: "graph-bar",
            span { class: "graph-modes", role: "group", aria_label: "Show as",
                {mode(MapMode::Graph, "Map")}
                {mode(MapMode::List, "List")}
            }
            span { class: "graph-modes", role: "group", aria_label: "Target",
                for m in crate::logic::arch::TargetMode::ALL {
                    button {
                        key: "{m.key()}",
                        class: "btn small",
                        r#type: "button",
                        "aria-pressed": if v.target == m { "true" } else { "false" },
                        title: match m {
                            crate::logic::arch::TargetMode::Actual => "Only what is built",
                            crate::logic::arch::TargetMode::Both => "What is built and what is planned",
                            crate::logic::arch::TargetMode::Target => "The planned and retiring parts, with the rest faded",
                        },
                        onclick: move |_| set(store, |x| x.target = m),
                        "{m.label()}"
                    }
                }
            }
            if level.as_ref().is_some_and(|l| !l.links.is_empty()) && v.mode != MapMode::List {
                button {
                    class: if v.mode == MapMode::Auto { "btn small arch-all auto" } else { "btn small arch-all" },
                    r#type: "button",
                    "aria-pressed": if *all.read() { "true" } else { "false" },
                    onclick: move |_| {
                        let on = *all.peek();
                        all.set(!on);
                    },
                    "Show all links"
                }
            }
            button {
                class: "btn small",
                r#type: "button",
                "aria-pressed": if v.heat.is_some() { "true" } else { "false" },
                title: "Colour each part by how merged work there went",
                onclick: move |_| set(store, |x| x.heat = if x.heat.is_some() { None } else { Some(Measure::default()) }),
                "Heat"
            }
            if let Some(m) = v.heat {
                label { class: "select",
                    "Count "
                    select {
                        value: "{m.key()}",
                        onchange: move |e| {
                            let k = e.value();
                            set(store, |x| x.heat = Measure::from_key(&k).or(x.heat));
                        },
                        for o in Measure::ALL {
                            option { key: "{o.key()}", value: "{o.key()}", "{o.label()}" }
                        }
                    }
                }
                label { class: "select",
                    "Over "
                    select {
                        value: "{heat::window_days(v.window)}",
                        onchange: move |e| {
                            let w: u32 = e.value().parse().unwrap_or(0);
                            set(store, |x| x.window = if w == heat::WINDOWS[0] { 0 } else { w });
                        },
                        for d in heat::WINDOWS {
                            option { key: "{d}", value: "{d}", "{d} days" }
                        }
                    }
                }
            }
            if repos.len() > 1 {
                label { class: "select",
                    "Repo "
                    select {
                        value: "{t.repo}",
                        onchange: move |e| {
                            let r = e.value();
                            set(store, |x| {
                                x.repo = Some(r);
                                x.at = None;
                                x.part = None;
                            });
                        },
                        for r in repos.iter() {
                            option { key: "{r}", value: "{r}", "{r}" }
                        }
                    }
                }
            } else {
                span { class: "arch-repo", "{t.repo}" }
            }
            if let Some(c) = commit {
                span { class: "note", "{c}" }
            }
            if level.as_ref().is_some_and(|l| !l.trail.is_empty()) {
                button {
                    class: "btn small ghost",
                    r#type: "button",
                    onclick: move |_| {
                        let up = level.as_ref().and_then(|l| l.trail.last()).map(|c| c.id.clone());
                        go(store, up);
                    },
                    "Up one level"
                }
            }
        }
    }
}

/// What the Ask button remembers across a re-read of the page: it lives with the repo's map, so
/// reading the tree again does not lose it.
#[derive(Clone, Copy)]
struct AskState {
    /// An ask was taken and the page has not yet shown the pass it opens.
    asked: Signal<bool>,
    sending: Signal<bool>,
    said: Signal<Option<String>>,
    /// Sends the ask from the map's own scope: its task outlives a swap of the row and ends with
    /// the map.
    ask: Callback<crate::logic::features::Request>,
}

/// The architecture station's line for the repo: how often it sweeps the files, the pass open
/// now, and a button to ask for a review (or a first draft, with no files) between sweeps.
#[component]
fn StationRow(t: ArchTree, reread: EventHandler<()>) -> Element {
    let store: Store = use_context();
    let st: AskState = use_context();
    let (asked, sending, said) = (st.asked, st.sending, st.said);
    let has_files = t.tree.is_some();
    let now = *store.now.read();
    let line = station_line(t.station.as_ref(), has_files, now);
    let open = t.station.as_ref().and_then(|s| s.open.clone());
    let last = t
        .station
        .as_ref()
        .filter(|s| s.open.is_none())
        .and_then(|s| s.last.clone());
    let drift = t.drift.clone();
    let can = can_ask(&t, app::signed_in(store).is_some(), app::on_fixture(store));
    // Once the page shows the pass, the ask is done and its words with it.
    let waiting = *asked.read() && !pass_open(&t);
    let ask = can || waiting;
    let busy = *sending.read();
    let label = if waiting {
        "Asked"
    } else if has_files {
        "Ask for a review"
    } else {
        "Ask for a first draft"
    };
    let heard = if pass_open(&t) {
        String::new()
    } else {
        said.read().clone().unwrap_or_default()
    };
    let send = move |_| {
        if let Some(r) = review_request(&t) {
            st.ask.call(r);
        }
    };
    rsx! {
        div { class: "arch-station", role: "group", aria_label: "Architecture station",
            p { class: "note",
                "{line}"
                if let Some(p) = open {
                    " "
                    if let Some(id) = p.item.clone() {
                        ItemLink { id, label: Some(p.title.clone()) }
                    }
                }
                if let Some(p) = last.filter(|p| p.item.is_some()) {
                    " Last pass: "
                    ItemLink { id: p.item.clone().unwrap_or_default(), label: Some(p.title.clone()) }
                    "."
                }
            }
            if let Some(d) = drift {
                DriftLine { d }
            }
            if ask {
                button {
                    class: "btn small",
                    r#type: "button",
                    disabled: busy || waiting,
                    onclick: send,
                    if busy { "Asking" } else { "{label}" }
                }
            }
            // Always in the page, so a screen reader hears the text when it is filled in.
            p {
                class: "note",
                role: "status",
                aria_busy: if busy { "true" } else { "false" },
                "{heard}"
            }
        }
    }
}

/// The tracker's last count of what the files leave out, with its trend as a small line and in
/// words beside it.
#[component]
fn DriftLine(d: crate::logic::arch::Drift) -> Element {
    let line = crate::logic::arch::drift_line(&d);
    let trend = crate::logic::arch::drift_trend(&d);
    let points = crate::logic::arch::sparkline(&d.points, 80.0, 16.0);
    let shown = trend.clone().unwrap_or_default();
    rsx! {
        p { class: "note arch-drift",
            "{line}"
            if !points.is_empty() {
                " "
                svg {
                    class: "arch-spark",
                    width: "80",
                    height: "16",
                    view_box: "0 -1 80 18",
                    "aria-hidden": "true",
                    polyline { points: "{points}" }
                }
            }
            if trend.is_some() {
                " {shown}"
            }
        }
    }
}

/// The trail from the system down to where the map is.
#[component]
fn Crumbs(level: Level) -> Element {
    let store: Store = use_context();
    if level.trail.is_empty() {
        return rsx! {};
    }
    rsx! {
        nav { class: "arch-crumbs", aria_label: "Where you are",
            ol {
                for c in level.trail.iter().cloned() {
                    li { key: "{c.id}",
                        button {
                            class: "btn small link-like",
                            r#type: "button",
                            onclick: {
                                let id = c.id.clone();
                                move |_| go(store, Some(id.clone()))
                            },
                            "{c.name}"
                        }
                    }
                }
                li { "aria-current": "location", "{level.at.name}" }
            }
        }
    }
}

#[component]
fn Drawing(
    level: Level,
    v: ArchView,
    places: Places,
    all: bool,
    waiting: Vec<crate::logic::structure::Waiting>,
    drift: Option<crate::logic::arch::Drift>,
    hot: Option<Hot>,
) -> Element {
    let shown_of = |id: &str| -> Option<Shown> {
        let (m, h) = (v.heat?, hot.as_ref()?);
        Some(heat::shown(h.of(id), m, h.min_sample))
    };
    let mut hover = use_signal(|| None::<String>);
    let sel = v
        .part
        .clone()
        .filter(|p| level.parts.iter().any(|x| &x.id == p));
    // The box in focus: the one selected, else the one pointed at or tabbed to.
    let pointed = hover
        .read()
        .clone()
        .filter(|p| level.parts.iter().any(|x| &x.id == p));
    let focus_id = sel.clone().or(pointed);
    let (near_parts, _) = focus_id
        .as_deref()
        .map(|s| near(&level, s))
        .unwrap_or_default();
    // Without Show all links, only the box in focus has lines, laid out for just those.
    let mut shown = if all {
        level.clone()
    } else {
        links_of(&level, focus_id.as_deref())
    };
    // A link waiting on a ruling always shows: it is what a person has to look at.
    let pending = crate::logic::structure::drawn_waiting(&level, &waiting);
    shown.links.extend(pending.iter().map(|(l, _)| l.clone()));
    let d = layout_around(&shown, focus_id.as_deref());
    let (w, h) = (d.width, d.height);
    // An item in focus marks the boxes its places are in, at every level down to them.
    let focus = v
        .item
        .as_deref()
        .map(|i| parts_holding(&level, &places, i))
        .unwrap_or_default();
    let frame = d.frame;
    let has = |side: Side| level.parts.iter().any(|p| p.side == side);
    let (users, used) = (has(Side::Users), has(Side::Used));
    let used_x = frame.x + frame.w + crate::logic::feature_graph::geometry::GAP_X;
    let heading_y = frame.y + FRAME_TOP - 12.0;
    let frame_title = format!("{} \u{b7} {}", level.at.name, kind_label(&level.at.kind));
    let inside_word = parts_word(&level.at.kind);
    let empty = !level.parts.iter().any(|p| p.side == Side::In);
    let sig = d.signature.clone();
    let touches = |l: &crate::logic::arch::DrawnLink| {
        focus_id
            .as_deref()
            .is_some_and(|f| l.from == f || l.to == f)
    };
    let paths: Vec<(usize, String, String, String)> = d
        .links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if l.pending {
                let title = pending
                    .iter()
                    .find(|(x, _)| x.from == l.from && x.to == l.to)
                    .map(|(_, ws)| crate::logic::structure::waiting_title(ws))
                    .unwrap_or_default();
                return (i, l.path.clone(), "edge pending".to_string(), title);
            }
            let class = if focus_id.is_none() {
                "edge"
            } else if touches(l) {
                "edge in-chain"
            } else {
                "edge dim"
            };
            let own = level
                .links
                .iter()
                .find(|x| x.from == l.from && x.to == l.to && !x.pending);
            let mut class = class.to_string();
            if own.is_some_and(|x| x.planned) {
                class.push_str(" planned");
            }
            let breaks = own.and_then(|x| crate::logic::arch::breaks_text(&level, x));
            if breaks.is_some() {
                class.push_str(" breaks");
            }
            let title = match (own, breaks) {
                (Some(x), Some(b)) => format!("{b}. {}", link_text(&level, x)),
                (Some(x), None) => link_text(&level, x),
                _ => String::new(),
            };
            (i, l.path.clone(), class, title)
        })
        .collect();
    // A link that breaks a rule carries a mark on the line, whatever is in focus.
    let broken: Vec<(usize, f64, f64, String)> = d
        .links
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let own = level
                .links
                .iter()
                .find(|x| x.from == l.from && x.to == l.to && !x.pending)?;
            let b = crate::logic::arch::breaks_text(&level, own)?;
            Some((i, l.mid.0, l.mid.1, b))
        })
        .collect();
    let target_mode = v.target;
    // Each waiting line carries its mark in words, so colour and dashes are not the only sign.
    let marks: Vec<(usize, f64, f64)> = d
        .links
        .iter()
        .enumerate()
        .filter(|(_, l)| l.pending)
        .map(|(i, l)| (i, l.mid.0, l.mid.1))
        .collect();
    // A line that stands for more than one link says how many, on the lines in focus.
    let counts: Vec<(usize, f64, f64, String)> = d
        .links
        .iter()
        .enumerate()
        .filter(|(_, l)| l.count > 1 && (focus_id.is_none() || touches(l)))
        .map(|(i, l)| (i, l.mid.0, l.mid.1, format!("\u{d7}{}", l.count)))
        .collect();
    rsx! {
        div {
            class: "graph-scroll map-scroll arch-scroll",
            tabindex: "0",
            role: "group",
            aria_label: "Architecture of {level.at.name}. Tab visits each part; Enter opens it.",
            svg {
                class: "graph-canvas map-canvas arch-canvas",
                width: "{w.round()}",
                height: "{h.round()}",
                view_box: "0 0 {w} {h}",
                role: "presentation",
                defs {
                    marker {
                        id: "arch-arrow",
                        view_box: "0 0 10 10",
                        ref_x: "9",
                        ref_y: "5",
                        marker_width: "9",
                        marker_height: "9",
                        "markerUnits": "userSpaceOnUse",
                        orient: "auto-start-reverse",
                        path { d: "M0 0L10 5L0 10z", class: "arrowhead" }
                    }
                    marker {
                        id: "arch-arrow-open",
                        view_box: "0 0 10 10",
                        ref_x: "9",
                        ref_y: "5",
                        marker_width: "9",
                        marker_height: "9",
                        "markerUnits": "userSpaceOnUse",
                        orient: "auto-start-reverse",
                        path { d: "M0 0L10 5L0 10", class: "arrowhead-open", fill: "none" }
                    }
                    pattern {
                        id: "arch-hatch",
                        width: "8",
                        height: "8",
                        "patternUnits": "userSpaceOnUse",
                        "patternTransform": "rotate(45)",
                        line { class: "arch-hatch-line", x1: "0", y1: "0", x2: "0", y2: "8" }
                    }
                }
                if users {
                    text { class: "arch-side", x: "16", y: "{heading_y}", "Uses it" }
                }
                if used {
                    text { class: "arch-side", x: "{used_x}", y: "{heading_y}", "It uses" }
                }
                g { class: "arch-frame",
                    rect { class: "arch-frame-box", x: "{frame.x}", y: "{frame.y}", width: "{frame.w}", height: "{frame.h}", rx: "10" }
                    text { class: "arch-frame-title", x: "{frame.x + 18.0}", y: "{frame.y + 24.0}", "{frame_title}" }
                    text { class: "arch-frame-sub", x: "{frame.x + 18.0}", y: "{frame.y + 42.0}",
                        if empty { "No parts in the files" } else { "{inside_word}" }
                    }
                    if empty {
                        if let Some(s) = sig {
                            text { class: "arch-sig", x: "{frame.x + 18.0}", y: "{frame.y + 72.0}", "{s}" }
                        }
                    }
                }
                for (i, path, class, title) in paths {
                    path {
                        key: "{i}",
                        d: "{path}",
                        marker_end: if class.contains("planned") { "url(#arch-arrow-open)" } else { "url(#arch-arrow)" },
                        class: "{class}",
                        fill: "none",
                        "aria-label": "{title}",
                        title { "{title}" }
                    }
                }
                for (i, x, y, b) in broken {
                    g { key: "b{i}", class: "arch-breaks",
                        circle { cx: "{x}", cy: "{y}", r: "10" }
                        text { x: "{x}", y: "{y + 5.0}", text_anchor: "middle", "\u{2298}" }
                        title { "{b}" }
                    }
                }
                for (i, x, y) in marks {
                    g { key: "m{i}", class: "arch-pending",
                        rect { x: "{x - 54.0}", y: "{y - 9.0}", width: "108", height: "18", rx: "9" }
                        text { x: "{x}", y: "{y + 4.0}", text_anchor: "middle", "needs a ruling" }
                    }
                }
                for (i, x, y, n) in counts {
                    g { key: "c{i}", class: "arch-count",
                        rect { x: "{x - 14.0}", y: "{y - 9.0}", width: "28", height: "18", rx: "9" }
                        text { x: "{x}", y: "{y + 4.0}", text_anchor: "middle", "{n}" }
                    }
                }
                for (p, r) in d.boxes.iter().cloned() {
                    PartBox {
                        key: "{p.id}",
                        class: {
                            let mut c = format!("gnode arch-part k-{} side-{}", p.kind, side_key(p.side));
                            if sel.as_deref() == Some(p.id.as_str()) {
                                c.push_str(" selected");
                            } else if focus_id.as_deref() == Some(p.id.as_str()) {
                                c.push_str(" pointed");
                            } else if near_parts.contains(&p.id) {
                                c.push_str(" in-chain");
                            } else if !near_parts.is_empty() {
                                c.push_str(" dim");
                            } else if focus.contains(&p.id) {
                                c.push_str(" holds-item");
                            } else if !focus.is_empty() {
                                c.push_str(" dim");
                            }
                            match p.state {
                                Some(crate::logic::arch::PartState::Planned) => c.push_str(" state-planned"),
                                Some(crate::logic::arch::PartState::Retiring) => c.push_str(" state-retiring"),
                                None => {}
                            }
                            if target_mode == crate::logic::arch::TargetMode::Target
                                && crate::logic::arch::faded_in_target(&p)
                            {
                                c.push_str(" target-fade");
                            }
                            c
                        },
                        work: work_in(&places, &p.id).len(),
                        drift: crate::logic::arch::drift_badge(drift.as_ref(), &p.id).unwrap_or(0),
                        heat: shown_of(&p.id),
                        label: {
                            let mut l = part_text(&level, &p);
                            let n = work_in(&places, &p.id).len();
                            if n > 0 {
                                l.push_str(&format!(", {}", plural(n, "open item")));
                            }
                            if let Some(g) = crate::logic::arch::drift_badge(drift.as_ref(), &p.id) {
                                l.push_str(&format!(", {}", crate::logic::arch::drift_badge_text(g)));
                            }
                            if let Some(h) = shown_of(&p.id) {
                                l.push_str(&format!(", {}", h.text));
                            }
                            l
                        },
                        pressed: sel.as_deref() == Some(p.id.as_str()),
                        x: r.x,
                        y: r.y,
                        onpoint: move |id: Option<String>| hover.set(id),
                        p,
                    }
                }
            }
        }
    }
}

fn id_of(p: &Part) -> String {
    p.id.clone()
}

fn side_key(s: Side) -> &'static str {
    match s {
        Side::In => "in",
        Side::Users => "users",
        Side::Used => "used",
    }
}

#[component]
fn PartBox(
    p: Part,
    class: String,
    label: String,
    pressed: bool,
    x: f64,
    y: f64,
    work: usize,
    drift: u32,
    heat: Option<Shown>,
    onpoint: EventHandler<Option<String>>,
) -> Element {
    let store: Store = use_context();
    let (l1, l2) = part_lines(&p);
    // With heat on, the second line carries the rate, so colour is never the only sign.
    let l2 = heat.as_ref().map_or(l2, |h| h.text.clone());
    let heat_step = heat.as_ref().and_then(|h| h.step);
    let thin = heat
        .as_ref()
        .is_some_and(|h| h.step.is_none() && h.text.starts_with("too few"));
    let glyph = heat_step.map(heat::glyph).unwrap_or_default();
    let tag = crate::logic::arch::state_tag(&p);
    let l1 = match tag {
        Some(t) => format!("{t} \u{b7} {l1}"),
        None => l1,
    };
    let retiring = p.state == Some(crate::logic::arch::PartState::Retiring);
    let broken = p.violations;
    let (enter, focused) = (id_of(&p), id_of(&p));
    let id = p.id.clone();
    let pick = id.clone();
    let open = id.clone();
    let key_id = id.clone();
    rsx! {
        g {
            class: "{class}",
            id: part_dom(&id),
            tabindex: "0",
            role: "button",
            "aria-label": "{label}",
            "aria-pressed": if pressed { "true" } else { "false" },
            transform: "translate({x} {y})",
            onclick: move |_| {
                let id = pick.clone();
                set(store, |x| x.part = if x.part.as_deref() == Some(id.as_str()) { None } else { Some(id) });
            },
            ondoubleclick: move |_| go(store, Some(open.clone())),
            onmouseenter: move |_| onpoint.call(Some(enter.clone())),
            onmouseleave: move |_| onpoint.call(None),
            onfocus: move |_| onpoint.call(Some(focused.clone())),
            onblur: move |_| onpoint.call(None),
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Enter {
                    e.prevent_default();
                    go(store, Some(key_id.clone()));
                } else if e.key().to_string() == " " {
                    e.prevent_default();
                    let id = key_id.clone();
                    set(store, |x| x.part = Some(id));
                }
            },
            rect { class: "gbox", width: "{W}", height: "{H}", rx: "6" }
            if let Some(n) = heat_step.filter(|n| *n > 0) {
                rect { class: "arch-heat heat-{n}", width: "{W}", height: "{H}", rx: "6" }
            }
            if thin {
                rect { class: "arch-thin", width: "{W}", height: "{H}", rx: "6", fill: "url(#arch-hatch)" }
            }
            if retiring {
                rect { class: "arch-hatch", width: "{W}", height: "{H}", rx: "6", fill: "url(#arch-hatch)" }
            }
            text { class: "gline1", x: "10", y: "20", "{l1}" }
            text { class: if heat.is_some() { "gline2 arch-heat-text" } else { "gline2" }, x: "10", y: "38", "{l2}" }
            if !glyph.is_empty() {
                text { class: "arch-heat-glyph", x: "{W - 8.0}", y: "{H - 8.0}", text_anchor: "end", "aria-hidden": "true", "{glyph}" }
            }
            if let Some(b) = work_badge(work) {
                g { class: "arch-work",
                    rect { x: "{W - 38.0}", y: "-9", width: "32", height: "18", rx: "9" }
                    text { x: "{W - 22.0}", y: "4", text_anchor: "middle", "{b}" }
                }
            }
            if drift > 0 {
                g { class: "arch-drift-badge",
                    rect { x: "{W - 122.0}", y: "-9", width: "38", height: "18", rx: "9" }
                    text { x: "{W - 103.0}", y: "4", text_anchor: "middle", "+{drift}" }
                }
            }
            if broken > 0 {
                g { class: "arch-broken",
                    rect { x: "{W - 80.0}", y: "-9", width: "38", height: "18", rx: "9" }
                    text { x: "{W - 61.0}", y: "4", text_anchor: "middle", "\u{2298} {broken}" }
                }
            }
            title { "{label}" }
        }
    }
}

/// What the selected part is, or the level itself when nothing is selected.
#[component]
fn Detail(level: Level, v: ArchView, places: Places, t: ArchTree, hot: Option<Hot>) -> Element {
    let store: Store = use_context();
    let sel = v
        .part
        .as_deref()
        .and_then(|p| level.parts.iter().find(|x| x.id == p))
        .cloned();
    let links: Vec<String> = match &sel {
        Some(p) => level
            .links
            .iter()
            .filter(|l| l.from == p.id || l.to == p.id)
            .map(|l| link_text(&level, l))
            .collect(),
        None => vec![],
    };
    rsx! {
        div { class: "graph-detail arch-detail", aria_live: "polite",
            match sel {
                Some(p) => {
                    let open = p.id.clone();
                    let inside = (p.inside > 0).then(|| plural(p.inside, "element"));
                    rsx! {
                        p {
                            strong { "{p.name}" }
                            span { class: "note", " {kind_label(&p.kind)}" }
                            if let Some(i) = inside {
                                span { class: "note", " \u{b7} {i} inside" }
                            }
                        }
                        if let Some(a) = &p.about {
                            p { "{a}" }
                        }
                        if let Some(path) = &p.path {
                            PathLine { t: t.clone(), path: path.clone() }
                        }
                        if let Some(s) = &p.signature {
                            pre { class: "arch-signature", code { "{s}" } }
                        }
                        RulesOf { level: level.clone(), part: p.clone() }
                        if !links.is_empty() {
                            ul { class: "arch-links",
                                for l in links {
                                    li { key: "{l}", "{l}" }
                                }
                            }
                        }
                        button {
                            class: "btn small",
                            r#type: "button",
                            onclick: move |_| go(store, Some(open.clone())),
                            if p.inside > 0 { "Open {p.name}" } else { "Show what it links to" }
                        }
                        WorkHere { id: p.id.clone(), name: p.name.clone(), places: places.clone() }
                        if let (Some(m), Some(h)) = (v.heat, hot.clone()) {
                            HeatHere { id: p.id.clone(), m, hot: h, level: None }
                        }
                    }
                }
                None => rsx! {
                    if let Some(path) = &level.path {
                        PathLine { t: t.clone(), path: path.clone() }
                    }
                    if let Some(s) = &level.signature {
                        pre { class: "arch-signature", code { "{s}" } }
                    }
                    if !level.uses.is_empty() {
                        p { span { class: "note", "Uses " } {names(&level.uses)} }
                    }
                    if !level.used_by.is_empty() {
                        p { span { class: "note", "Used by " } {names(&level.used_by)} }
                    }
                    if level.rules.iter().any(|r| r.here) {
                        div { class: "arch-rules",
                            p { class: "note", "Rules that cover {level.at.name}:" }
                            ul { class: "arch-links",
                                for r in level.rules.iter().filter(|r| r.here) {
                                    li { key: "{r.deny.join(\",\")} | {r.uses.join(\",\")}",
                                        "Must not use {r.uses.join(\", \")}"
                                        if let Some(a) = &r.about {
                                            span { class: "note", ": {a}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    p { class: "note", "Select a box to see what it is and what it links to. Double-click or press Enter to open it." }
                    WorkHere { id: level.at.id.clone(), name: level.at.name.clone(), places: places.clone() }
                    if let (Some(m), Some(h)) = (v.heat, hot.clone()) {
                        HeatHere { id: level.at.id.clone(), m, hot: h, level: Some(level.clone()) }
                    }
                },
            }
        }
    }
}

/// Where an element lives, with a link to its code where the source has one.
#[component]
fn PathLine(t: ArchTree, path: String) -> Element {
    let href = code_href(&t, &path);
    rsx! {
        p {
            span { class: "note", "In " }
            code { "{path}" }
            if let Some(h) = href {
                " "
                a { class: "small", href: "{h}", rel: "noopener noreferrer", target: "_blank", "Open the code" }
            }
        }
    }
}

fn names(list: &[crate::logic::arch::Crumb]) -> String {
    list.iter()
        .map(|c| c.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The same level as rows: the parts inside, then what uses it and what it uses.
#[component]
fn List(level: Level, places: Places, heat: Option<Measure>, hot: Option<Hot>) -> Element {
    // With heat on, the parts inside sort hottest first and each row says its rate.
    let ranked: Option<Vec<(String, Shown)>> = heat.zip(hot.as_ref()).map(|(m, h)| {
        heat::ranked(&level, h, m)
            .into_iter()
            .map(|(p, s)| (p.id.clone(), s))
            .collect()
    });
    let groups: Vec<(&'static str, String, Vec<Part>)> = [
        (Side::In, "in", parts_word(&level.at.kind).to_string()),
        (Side::Users, "users", "Uses it".to_string()),
        (Side::Used, "used", "It uses".to_string()),
    ]
    .into_iter()
    .map(|(side, key, label)| {
        let mut rows: Vec<Part> = level
            .parts
            .iter()
            .filter(|p| p.side == side)
            .cloned()
            .collect();
        if let Some(r) = ranked.as_ref().filter(|_| side == Side::In) {
            rows.sort_by_key(|p| {
                r.iter()
                    .position(|(id, _)| *id == p.id)
                    .unwrap_or(usize::MAX)
            });
        }
        (key, label, rows)
    })
    .filter(|(_, _, rows)| !rows.is_empty())
    .collect();
    rsx! {
        div { class: "graph-list map-list arch-list",
            if groups.is_empty() {
                p { class: "empty", "{level.at.name} has no parts and no links in the files." }
            }
            for (key, label, rows) in groups {
                section { key: "{key}", class: "graph-group", aria_labelledby: "arch-group-{key}",
                    h3 { class: "graph-group-title", id: "arch-group-{key}",
                        "{label} "
                        span { class: "count", "{rows.len()}" }
                    }
                    ul { class: "graph-rows",
                        for p in rows {
                            Row {
                                key: "{p.id}",
                                level: level.clone(),
                                work: work_in(&places, &p.id).len(),
                                heat: ranked.as_ref().and_then(|r| r.iter().find(|(id, _)| *id == p.id)).map(|(_, s)| s.text.clone()),
                                p,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Row(level: Level, p: Part, work: usize, heat: Option<String>) -> Element {
    let store: Store = use_context();
    let (uses, used) = crate::logic::arch::link_counts(&level, &p.id);
    let mut bits = vec![kind_label(&p.kind)];
    if let Some(t) = crate::logic::arch::state_tag(&p) {
        bits.insert(0, t.to_owned());
    }
    if p.violations > 0 {
        bits.insert(0, format!("Breaks {}", plural(p.violations, "rule")));
    }
    if p.inside > 0 {
        bits.push(format!("{} inside", p.inside));
    }
    if uses > 0 {
        bits.push(format!("uses {uses}"));
    }
    if used > 0 {
        bits.push(format!("used by {used}"));
    }
    if work > 0 {
        bits.push(plural(work, "open item"));
    }
    if let Some(h) = heat {
        bits.push(h);
    }
    let line = bits.join(" \u{b7} ");
    let open = p.id.clone();
    rsx! {
        li { class: "graph-row arch-row",
            button {
                class: "btn small link-like",
                r#type: "button",
                onclick: move |_| go(store, Some(open.clone())),
                "{p.name}"
            }
            span { class: "note", " {line}" }
            if let Some(a) = &p.about {
                span { class: "arch-row-about", " {crate::logic::feature_graph::clip(a, 120)}" }
            }
        }
    }
}

/// What `kbl-tool arch check` found wrong in the repo's files.
#[component]
fn Problems(t: ArchTree) -> Element {
    if t.problems.is_empty() {
        return rsx! {};
    }
    let count = plural(t.problems.len(), "problem");
    rsx! {
        details { class: "arch-problems",
            summary { "{count} in the files" }
            ul {
                for (i, p) in t.problems.iter().enumerate() {
                    li { key: "{i}", "{p.line()}" }
                }
            }
        }
    }
}

/// Most items one box's detail lists before it counts the rest.
const WORK_ROWS: usize = 12;

/// The open items with a place in or under element `id`: select one to mark its places.
#[component]
fn WorkHere(id: String, name: String, places: Places) -> Element {
    let store: Store = use_context();
    let here = work_in(&places, &id);
    if here.is_empty() {
        return rsx! {};
    }
    let more = here.len().saturating_sub(WORK_ROWS);
    let rows: Vec<(String, String, String)> = here
        .iter()
        .take(WORK_ROWS)
        .map(|p| {
            let stage = p.stage.as_deref().map(stage_label).unwrap_or_default();
            (p.item.clone(), p.title.clone(), stage.to_string())
        })
        .collect();
    let focused = store.arch.read().item.clone();
    rsx! {
        div { class: "arch-work-here",
            h3 { class: "graph-group-title", "Open work in {name} " span { class: "count", "{here.len()}" } }
            ul { class: "graph-rows",
                for (item, title, stage) in rows {
                    li { key: "{item}", class: "graph-row",
                        button {
                            class: "btn small link-like",
                            r#type: "button",
                            "aria-pressed": if focused.as_deref() == Some(item.as_str()) { "true" } else { "false" },
                            onclick: {
                                let item = item.clone();
                                move |_| set(store, |x| {
                                    x.item = if x.item.as_deref() == Some(item.as_str()) { None } else { Some(item.clone()) };
                                })
                            },
                            span { class: "mono", "{item}" }
                            span { dir: "auto", " {title}" }
                        }
                        if !stage.is_empty() {
                            span { class: "note", " {stage}" }
                        }
                    }
                }
            }
            if more > 0 {
                p { class: "note", "{plural(more, \"more item\")} not listed." }
            }
        }
    }
}

/// Where the item in focus sits: each of its places as a trail you can go to, and why.
#[component]
fn Focus(tree: String, places: Places, item: String) -> Element {
    let store: Store = use_context();
    let clear = rsx! {
        button {
            class: "btn small ghost",
            r#type: "button",
            onclick: move |_| set(store, |x| x.item = None),
            "Stop marking"
        }
    };
    let Some(p) = spots_of(&places, &item) else {
        let why = places
            .unplaced
            .iter()
            .find(|u| u.item == item)
            .map(unplaced_reason)
            .unwrap_or_else(|| "It is not open work in this repo.".into());
        return rsx! {
            div { class: "arch-focus", role: "status",
                p {
                    "Item "
                    ItemLink { id: item.clone(), label: item.clone() }
                    " has no place on this map. {why} "
                    {clear}
                }
            }
        };
    };
    let spots: Vec<(String, String, String, Option<String>)> = p
        .spots
        .iter()
        .map(|s| {
            let trail = level_of(&tree, Some(&s.element))
                .map(|l| {
                    l.trail
                        .iter()
                        .skip(1)
                        .map(|c| c.name.clone())
                        .chain([l.at.name.clone()])
                        .collect::<Vec<_>>()
                        .join(" \u{203a} ")
                })
                .unwrap_or_else(|_| s.element.clone());
            let parent = s.element.rsplit_once('/').map(|(up, _)| up.to_string());
            (s.element.clone(), trail, spot_reason(s), parent)
        })
        .collect();
    rsx! {
        div { class: "arch-focus", role: "status",
            p {
                "Marked: item "
                ItemLink { id: p.item.clone(), label: p.item.clone() }
                span { dir: "auto", " {p.title}" }
                ". It sits in {plural(spots.len(), \"place\")}. "
                {clear}
            }
            ul { class: "arch-spots",
                for (element, trail, why, parent) in spots {
                    li { key: "{element}",
                        button {
                            class: "btn small link-like",
                            r#type: "button",
                            onclick: {
                                let element = element.clone();
                                let parent = parent.clone();
                                move |_| set(store, |x| {
                                    x.at = parent.clone();
                                    x.part = Some(element.clone());
                                })
                            },
                            "{trail}"
                        }
                        span { class: "note", " {why}" }
                    }
                }
            }
        }
    }
}

/// The repo's open items the map can't place, and why.
#[component]
fn NotPlaced(places: Places) -> Element {
    if places.unplaced.is_empty() && places.omitted == 0 {
        return rsx! {};
    }
    let count = plural(places.unplaced.len(), "open item");
    rsx! {
        details { class: "arch-problems arch-unplaced",
            summary { "{count} with no place on the map" }
            p { class: "note",
                "An item is placed by the paths in its files entry and the code it is linked to. "
                if places.omitted > 0 {
                    "{plural(places.omitted, \"more item\")} were not looked at."
                }
            }
            ul {
                for u in places.unplaced.iter().cloned() {
                    li { key: "{u.item}",
                        ItemLink { id: u.item.clone(), label: u.item.clone() }
                        span { dir: "auto", " {u.title}: " }
                        span { class: "note", "{unplaced_reason(&u)}" }
                    }
                }
            }
        }
    }
}

/// The links open requests add here that no person has covered yet, in words: the map draws
/// the ones it can place at this level, and this lists every one with the item that adds it.
#[component]
fn WaitingLinks(waiting: Vec<crate::logic::structure::Waiting>) -> Element {
    use crate::logic::structure::link_text;
    let store: Store = use_context();
    rsx! {
        section { class: "arch-waiting", aria_labelledby: "arch-waiting-title",
            h3 { class: "panel-sec", id: "arch-waiting-title", "Links waiting on a person" }
            p { class: "note", "Open requests add these links between components. Each needs an approval or a ruling before its request can merge." }
            ul { class: "child-list",
                for w in waiting {
                    li { key: "{w.item}/{w.link.from}/{w.link.to}",
                        span { class: "structure-link", "{link_text(&w.link.from, &w.link.to)}" }
                        " "
                        button {
                            class: "since-link",
                            r#type: "button",
                            onclick: {
                                let id = w.item.clone();
                                move |_| app::open_item(store, Some(id.clone()))
                            },
                            "{w.title}"
                        }
                    }
                }
            }
        }
    }
}

/// What a part must not use, from the files' rules, and how many of its uses break one. Calls
/// in the code are not held to the rules here; CI does that with a call graph.
#[component]
fn RulesOf(level: Level, part: Part) -> Element {
    let rules: Vec<crate::logic::arch::LevelRule> = part
        .rules
        .iter()
        .filter_map(|i| level.rules.get(*i).cloned())
        .collect();
    if rules.is_empty() && part.violations == 0 {
        return rsx! {};
    }
    let broken = format!(
        "\u{2298} {} in the files {} a rule.",
        plural(part.violations, "use"),
        if part.violations == 1 {
            "breaks"
        } else {
            "break"
        }
    );
    rsx! {
        div { class: "arch-rules",
            if part.violations > 0 {
                p { class: "arch-rules-broken", "{broken}" }
            }
            if !rules.is_empty() {
                ul { class: "arch-links",
                    for r in rules {
                        li { key: "{r.deny.join(\",\")} | {r.uses.join(\",\")}",
                            "Must not use {r.uses.join(\", \")}"
                            if let Some(a) = &r.about {
                                span { class: "note", ": {a}" }
                            }
                        }
                    }
                }
                p { class: "note", "Calls in the code are not checked here; CI checks them." }
            }
        }
    }
}

/// What came of the work merged in the window at one element: its counts, the roots behind the
/// measure, and, for the level itself, the hottest parts inside as buttons that open them.
#[component]
fn HeatHere(id: String, m: Measure, hot: Hot, level: Option<Level>) -> Element {
    let store: Store = use_context();
    let h = hot.of(&id).cloned();
    let inside: Vec<(String, String, String)> = level
        .as_ref()
        .map(|l| {
            heat::hottest_inside(l, &hot, m)
                .into_iter()
                .map(|(p, s)| (p.id.clone(), p.name.clone(), s.text))
                .collect()
        })
        .unwrap_or_default();
    rsx! {
        div { class: "arch-heat-here",
            match h.filter(|h| h.merged > 0) {
                None => rsx! { p { class: "note", "No work merged here in the window." } },
                Some(h) => {
                    let shown = heat::shown(Some(&h), m, hot.min_sample);
                    let examples = h.examples(m);
                    rsx! {
                        p { span { class: "note", "Merged work: " } "{heat::counts_line(&h)}" }
                        p { class: "note", "{m.label()}: {shown.text}" }
                        if !examples.is_empty() {
                            p {
                                span { class: "note", "For example " }
                                for (n, e) in examples.into_iter().enumerate() {
                                    span { key: "{e}",
                                        if n > 0 { ", " }
                                        ItemLink { id: e.clone(), label: None }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !inside.is_empty() {
                p { class: "note", "Hottest inside:" }
                ul { class: "arch-links",
                    for (pid, name, text) in inside {
                        li { key: "{pid}",
                            button {
                                class: "btn small link-like",
                                r#type: "button",
                                onclick: move |_| go(store, Some(pid.clone())),
                                "{name}"
                            }
                            span { class: "note", " {text}" }
                        }
                    }
                }
            }
        }
    }
}
