//! The architecture map: a repo's `architecture/` files drawn one level at a time. The frame is
//! the element you are in and holds its parts, laid out so what uses sits left of what it uses;
//! what uses it from outside is on the left of the frame and what it uses on the right. Select a
//! box to see what it is and what it links to; open it to go one level down, and the trail above
//! climbs back. On a phone the same level is listed. The drawing is SVG with classes and no style
//! attribute, as everywhere else in the app.

use dioxus::prelude::*;

use super::Top;
use crate::app::{self, Store};
use crate::logic::arch::{
    ArchTree, ArchView, FRAME_TOP, Level, Part, Side, kind_label, layout, level_of, link_text,
    near, parse_repos, parse_tree, part_lines, part_text, parts_word, summary,
};
use crate::logic::feature_graph::geometry::{H, W};
use crate::logic::feature_graph::plural;
use crate::logic::work_map::MapMode;

const LEGEND: &str = "The frame is the element you are in, holding its parts. An arrow runs from a part to what it uses; what uses this element from outside stands on the left of the frame and what it uses on the right. Select a box to see what it is and what it links to; open it to see inside. The files live in the repo under architecture/ and are checked against the code in CI.";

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
        Some(Ok(t)) => rsx! { Tree { t, repos } },
    }
}

#[component]
fn Tree(t: ArchTree, repos: Vec<String>) -> Element {
    let store: Store = use_context();
    let v = store.arch.read().clone();
    let Some(text) = t.tree.clone() else {
        return rsx! {
            Bar { t: t.clone(), repos, v, level: None }
            p { class: "note", "The tracker has no architecture files for {t.repo} yet." }
            Problems { t }
        };
    };
    let level = level_of(&text, v.at.as_deref());
    match level {
        Err(why) => rsx! {
            Bar { t: t.clone(), repos, v, level: None }
            p { class: "note", "{why} " }
            button { class: "btn small", r#type: "button", onclick: move |_| go(store, None), "Go to the top" }
        },
        Ok(level) => {
            let line = summary(&level);
            let mode = v.mode;
            rsx! {
                Bar { t: t.clone(), repos, v: v.clone(), level: Some(level.clone()) }
                Crumbs { level: level.clone() }
                h2 { class: "title", id: "arch-title", "{kind_label(&level.at.kind)}: {level.at.name}" }
                p { class: "note", "{line}" }
                if let Some(a) = &level.about {
                    p { class: "arch-about", "{a}" }
                }
                match mode {
                    MapMode::Graph => rsx! {
                        p { class: "note graph-legend", "{LEGEND}" }
                        Drawing { level: level.clone(), v: v.clone() }
                    },
                    MapMode::List => rsx! { List { level: level.clone() } },
                    MapMode::Auto => rsx! {
                        div { class: "map-wide",
                            p { class: "note graph-legend", "{LEGEND}" }
                            Drawing { level: level.clone(), v: v.clone() }
                        }
                        div { class: "map-narrow", List { level: level.clone() } }
                    },
                }
                Detail { level, v }
                Problems { t }
            }
        }
    }
}

#[component]
fn Bar(t: ArchTree, repos: Vec<String>, v: ArchView, level: Option<Level>) -> Element {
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
fn Drawing(level: Level, v: ArchView) -> Element {
    let d = layout(&level);
    let (w, h) = (d.width, d.height);
    let sel = v
        .part
        .clone()
        .filter(|p| level.parts.iter().any(|x| &x.id == p));
    let (near_parts, near_links) = sel.as_deref().map(|s| near(&level, s)).unwrap_or_default();
    let frame = d.frame;
    let has = |side: Side| level.parts.iter().any(|p| p.side == side);
    let (users, used) = (has(Side::Users), has(Side::Used));
    let used_x = frame.x + frame.w + crate::logic::feature_graph::geometry::GAP_X;
    let heading_y = frame.y + FRAME_TOP - 12.0;
    let frame_title = format!("{} \u{b7} {}", level.at.name, kind_label(&level.at.kind));
    let inside_word = parts_word(&level.at.kind);
    let empty = !level.parts.iter().any(|p| p.side == Side::In);
    let sig = d.signature.clone();
    let paths: Vec<(usize, String, String, String)> = d
        .links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let class = if near_links.is_empty() {
                "edge"
            } else if near_links.contains(&i) {
                "edge in-chain"
            } else {
                "edge dim"
            };
            let title = level
                .links
                .iter()
                .find(|x| x.from == l.from && x.to == l.to)
                .map(|x| link_text(&level, x))
                .unwrap_or_default();
            (i, l.path.clone(), class.to_string(), title)
        })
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
                        marker_width: "8",
                        marker_height: "8",
                        orient: "auto-start-reverse",
                        path { d: "M0 0L10 5L0 10z", class: "arrowhead" }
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
                        class: "{class}",
                        fill: "none",
                        marker_end: "url(#arch-arrow)",
                        title { "{title}" }
                    }
                }
                for (p, r) in d.boxes.iter().cloned() {
                    PartBox {
                        key: "{p.id}",
                        class: {
                            let mut c = format!("gnode arch-part k-{} side-{}", p.kind, side_key(p.side));
                            if sel.as_deref() == Some(p.id.as_str()) {
                                c.push_str(" selected");
                            } else if near_parts.contains(&p.id) {
                                c.push_str(" in-chain");
                            } else if !near_parts.is_empty() {
                                c.push_str(" dim");
                            }
                            c
                        },
                        label: part_text(&level, &p),
                        pressed: sel.as_deref() == Some(p.id.as_str()),
                        x: r.x,
                        y: r.y,
                        p,
                    }
                }
            }
        }
    }
}

fn side_key(s: Side) -> &'static str {
    match s {
        Side::In => "in",
        Side::Users => "users",
        Side::Used => "used",
    }
}

#[component]
fn PartBox(p: Part, class: String, label: String, pressed: bool, x: f64, y: f64) -> Element {
    let store: Store = use_context();
    let (l1, l2) = part_lines(&p);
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
            text { class: "gline1", x: "10", y: "20", "{l1}" }
            text { class: "gline2", x: "10", y: "38", "{l2}" }
            title { "{label}" }
        }
    }
}

/// What the selected part is, or the level itself when nothing is selected.
#[component]
fn Detail(level: Level, v: ArchView) -> Element {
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
                            p { span { class: "note", "In " } code { "{path}" } }
                        }
                        if let Some(s) = &p.signature {
                            pre { class: "arch-signature", code { "{s}" } }
                        }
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
                    }
                }
                None => rsx! {
                    if let Some(path) = &level.path {
                        p { span { class: "note", "In " } code { "{path}" } }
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
                    p { class: "note", "Select a box to see what it is and what it links to. Double-click or press Enter to open it." }
                },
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
fn List(level: Level) -> Element {
    let groups: Vec<(&'static str, String, Vec<Part>)> = [
        (Side::In, "in", parts_word(&level.at.kind).to_string()),
        (Side::Users, "users", "Uses it".to_string()),
        (Side::Used, "used", "It uses".to_string()),
    ]
    .into_iter()
    .map(|(side, key, label)| {
        let rows: Vec<Part> = level
            .parts
            .iter()
            .filter(|p| p.side == side)
            .cloned()
            .collect();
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
                            Row { key: "{p.id}", level: level.clone(), p }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Row(level: Level, p: Part) -> Element {
    let store: Store = use_context();
    let (uses, used) = crate::logic::arch::link_counts(&level, &p.id);
    let mut bits = vec![kind_label(&p.kind)];
    if p.inside > 0 {
        bits.push(format!("{} inside", p.inside));
    }
    if uses > 0 {
        bits.push(format!("uses {uses}"));
    }
    if used > 0 {
        bits.push(format!("used by {used}"));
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
