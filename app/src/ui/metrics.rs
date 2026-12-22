//! The Metrics page: team numbers for a window of days, folded from the log, and trust in
//! agents' summaries from the tracker. None of it is per person or per agent. A page in its
//! own nav section rather than the TypeScript dashboard's modal, so it reads as part of the
//! specimen dashboard.

use dioxus::prelude::*;

use super::Top;
use crate::app::{self, Store};
use crate::logic::lanes::{
    GateLine, auto_merge_on, auto_merge_request, auto_merge_text, disagreed_text, gate_text,
    lane_name, root_signals, share_text, station_name,
};
use crate::logic::numbers::{Row, WINDOWS, metrics_text, trust_text};
use crate::logic::scorecard::{HEAD, Line, scorecard_text};
use crate::tracker::Outcome;

#[component]
pub fn Metrics() -> Element {
    let store: Store = use_context();
    let mut days = use_signal(|| 30u32);
    let d = *days.read();
    let report = app::metrics(store, d);
    rsx! {
        Top {
            title: "Metrics".to_string(),
            sub: "How the team's work flows, what it costs and how much a person steps in. No figure here names a person or an agent.".to_string(),
        }
        div { class: "metrics-window chips", role: "group", aria_label: "Window",
            for w in WINDOWS {
                button {
                    key: "{w}",
                    class: "chip",
                    r#type: "button",
                    "data-on": if w == d { Some("") } else { None },
                    aria_pressed: if w == d { "true" } else { "false" },
                    onclick: move |_| days.set(w),
                    "{w} days"
                }
            }
        }
        match report {
            None => rsx! {
                section { class: "surface later",
                    p { class: "title", "No numbers yet" }
                    p { class: "note", "The page reads its numbers from the log, which has not reached this page yet." }
                }
            },
            Some(r) => {
                let t = metrics_text(&r);
                rsx! {
                    if let Some(n) = t.clock_behind.clone() {
                        p { class: "metrics-note", "data-tone": "watch", "{n}" }
                    }
                    if let Some(n) = t.partial.clone() {
                        p { class: "metrics-note", "{n}" }
                    }
                    if let Some(n) = t.empty.clone() {
                        p { class: "metrics-note", "{n}" }
                    }
                    div { class: "grid metrics",
                        ScorecardSection { days: d }
                        section { class: "surface span-4",
                            div { class: "row", span { class: "title", "Done" } }
                            div { class: "num", "{t.done}" }
                            p { class: "note", "{t.throughput}" }
                        }
                        section { class: "surface span-4",
                            div { class: "row", span { class: "title", "Cost per done item" } }
                            p { class: "metrics-lead", "{t.cost}" }
                            if let Some(n) = t.cost_note.clone() {
                                p { class: "note", "{n}" }
                            }
                        }
                        section { class: "surface span-4",
                            div { class: "row", span { class: "title", "Touched by a person" } }
                            div { class: "num",
                                match t.touched_share {
                                    Some(p) => rsx! { "{p}%" },
                                    None => rsx! { "—" },
                                }
                            }
                            p { class: "note", "Of the items done in {t.window}." }
                        }
                        section { class: "surface span-8",
                            div { class: "row", span { class: "title", "Done per day" } }
                            DayBars { per_day: t.per_day.clone(), label: t.day_label.clone() }
                        }
                        section { class: "surface span-4",
                            div { class: "row", span { class: "title", "Done per week" } }
                            Table { head: vec!["Week".into(), "Done".into()], rows: t.weeks.clone(), empty: "No weeks in this window." }
                        }
                        Trust { days: d }
                        Lanes { days: d }
                        Incidents {}
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Time in each stage" } }
                            Table {
                                head: vec!["Stage".into(), "Items".into(), "p50".into(), "p85".into()],
                                rows: t.stages.clone(),
                                empty: "No stage times in this window.",
                            }
                        }
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Rework" } }
                            Table {
                                head: vec!["".into(), "Count".into(), "Per done item".into()],
                                rows: t.rework.clone(),
                                empty: "",
                            }
                        }
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Cost by model" } }
                            Table {
                                head: vec!["Model".into(), "Cost".into(), "Per done item".into()],
                                rows: t.cost_rows.clone(),
                                empty: "No usage reported in this window.",
                            }
                        }
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Supervision" } }
                            Table { head: vec!["".into(), "".into(), "".into()], rows: t.supervision.clone(), empty: "" }
                        }
                    }
                }
            }
        }
    }
}

/// The factory scorecard for the window: merged fixes, by lane and by model.
#[component]
fn ScorecardSection(days: u32) -> Element {
    let store: Store = use_context();
    let Some(s) = app::scorecard(store, days) else {
        return rsx! {};
    };
    let t = scorecard_text(&s);
    rsx! {
        section { class: "surface span-12",
            div { class: "row", span { class: "title", "Scorecard" } }
            p { class: "metrics-lead", "{t.summary}" }
            ScoreTable { group: "Fixes", lines: vec![t.overall.clone()] }
            if !t.lanes.is_empty() {
                ScoreTable { group: "Lane", lines: t.lanes.clone() }
                ScoreTable { group: "Model", lines: t.models.clone() }
            }
            if let Some(n) = t.marked.clone() {
                p { class: "note", "{n}" }
            }
            if let Some(n) = t.recent.clone() {
                p { class: "note", "{n}" }
            }
            p { class: "note",
                "Person minutes are not in the log, so this shows person touches and waiting. Escaped defects are only those KBL sees: a revert, a rollback, a reopen or a red default branch with one suspect."
            }
        }
    }
}

/// A row per group and a column per measure. It scrolls sideways on a narrow screen, so it
/// takes focus for a keyboard to scroll it.
#[component]
fn ScoreTable(group: &'static str, lines: Vec<Line>) -> Element {
    rsx! {
        div {
            class: "table-wrap",
            role: "region",
            tabindex: "0",
            aria_label: "Scorecard by {group}",
            table { class: "numbers scorecard",
                thead {
                    tr {
                        th { scope: "col", "{group}" }
                        for h in HEAD {
                            th { key: "{h}", scope: "col", "{h}" }
                        }
                    }
                }
                tbody {
                    for l in lines.iter() {
                        tr { key: "{l.name}",
                            th { scope: "row", "{l.name}" }
                            for (i , c) in l.cells.iter().enumerate() {
                                td { key: "{i}", "{c}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One bar a day, oldest first, heights in attributes so no element needs a style.
#[component]
fn DayBars(per_day: Vec<usize>, label: String) -> Element {
    const W: f64 = 600.0;
    const H: f64 = 120.0;
    let peak = per_day.iter().copied().max().unwrap_or(0).max(1) as f64;
    let n = per_day.len().max(1) as f64;
    let step = W / n;
    let bar = (step * 0.7).max(1.0);
    rsx! {
        figure { class: "day-bars",
            svg {
                view_box: "0 0 {W} {H + 2.0}",
                preserve_aspect_ratio: "none",
                role: "img",
                "aria-label": "{label}",
                line { class: "grid-line", x1: "0", x2: "{W}", y1: "{H}", y2: "{H}" }
                for (i , v) in per_day.iter().enumerate() {
                    if *v > 0 {
                        rect {
                            key: "{i}",
                            class: "day-bar",
                            x: "{i as f64 * step + (step - bar) / 2.0:.2}",
                            y: "{H - H * *v as f64 / peak:.2}",
                            width: "{bar:.2}",
                            height: "{H * *v as f64 / peak:.2}",
                            rx: "2",
                        }
                    }
                }
            }
            figcaption { class: "note", "{label}" }
        }
    }
}

#[component]
fn Table(head: Vec<String>, rows: Vec<Row>, empty: &'static str) -> Element {
    if rows.is_empty() {
        return rsx! { p { class: "note", "{empty}" } };
    }
    let labelled = head.iter().any(|h| !h.is_empty());
    rsx! {
        div { class: "table-wrap",
            table { class: "numbers",
                if labelled {
                    thead {
                        tr {
                            for (i , h) in head.iter().enumerate() {
                                th { key: "{i}", scope: "col", "{h}" }
                            }
                        }
                    }
                }
                tbody {
                    for (i , r) in rows.iter().enumerate() {
                        tr { key: "{i}",
                            th { scope: "row", "{r.label}" }
                            for (j , c) in r.cells.iter().enumerate() {
                                td { key: "{j}", "{c}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Trust in agents' summaries, from the tracker. Counts come first so a small sample is never
/// hidden behind a percentage.
#[component]
fn Trust(days: u32) -> Element {
    let mut store: Store = use_context();
    let mut asked = use_signal(|| 0u32);
    let read = use_resource(move || {
        let tracker = store.tracker.read().clone();
        let _ = asked.read();
        async move {
            match tracker {
                None => None,
                Some(t) => Some(t.summary_trust(days).await),
            }
        }
    });
    let body = match &*read.read() {
        None => rsx! { p { class: "note", "Reading the tracker." } },
        Some(None) => rsx! {
            p { class: "note", "Trust in agents' summaries comes from the tracker, which shows it to people signed in." }
            button { class: "btn small", r#type: "button", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
        },
        Some(Some(Err(o))) => {
            let why = match o {
                Outcome::Refused { why, .. } => why.clone(),
                Outcome::Failed { reason } => reason.clone(),
                _ => "The tracker did not answer.".to_string(),
            };
            rsx! {
                p { class: "note", "{why}" }
                button { class: "btn small", r#type: "button", onclick: move |_| asked += 1, "Try again" }
            }
        }
        Some(Some(Ok(t))) => {
            let x = trust_text(t);
            rsx! {
                p { class: "metrics-lead", "{x.headline}" }
                if let Some(s) = x.share.clone() {
                    div { class: "num", "data-small": if x.small { Some("") } else { None }, "{s}" }
                }
                if let Some(w) = x.warning.clone() {
                    p { class: "metrics-note", "data-tone": "watch", "{w}" }
                }
                p { class: "note", "{x.unrated}" }
                if let Some(u) = x.undated.clone() {
                    p { class: "note", "{u}" }
                }
            }
        }
    };
    rsx! {
        section { class: "surface span-12 trust",
            div { class: "row", span { class: "title", "Trust in summaries" } }
            {body}
        }
    }
}

/// Risk lanes in shadow mode, from the tracker: per lane, the merges and how many disagreed
/// with the lane, and per repo whether a lane-based merge may be offered. Raw counts only.
#[component]
fn Lanes(days: u32) -> Element {
    let mut store: Store = use_context();
    let mut asked = use_signal(|| 0u32);
    let read = use_resource(move || {
        let tracker = store.tracker.read().clone();
        let _ = asked.read();
        async move {
            match tracker {
                None => None,
                Some(t) => Some(t.lane_metrics(days).await),
            }
        }
    });
    let body = match &*read.read() {
        None => rsx! { p { class: "note", "Reading the tracker." } },
        Some(None) => rsx! {
            p { class: "note", "Risk lanes come from the tracker, which shows them to people signed in." }
            button { class: "btn small", r#type: "button", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
        },
        Some(Some(Err(o))) => {
            let why = match o {
                Outcome::Refused { why, .. } => why.clone(),
                Outcome::Failed { reason } => reason.clone(),
                _ => "The tracker did not answer.".to_string(),
            };
            rsx! {
                p { class: "note", "{why}" }
                button { class: "btn small", r#type: "button", onclick: move |_| asked += 1, "Try again" }
            }
        }
        Some(Some(Ok(m))) => {
            let rows: Vec<Row> = m
                .lanes
                .iter()
                .map(|l| Row {
                    label: lane_name(&l.lane).to_string(),
                    cells: vec![
                        l.merged.to_string(),
                        l.would_merge.to_string(),
                        l.escaped.to_string(),
                        disagreed_text(l),
                    ],
                })
                .collect();
            let gates: Vec<(GateLine, String, Option<String>, bool)> = m
                .gates
                .iter()
                .map(|g| {
                    (
                        g.clone(),
                        gate_text(g),
                        auto_merge_text(m, &g.repo),
                        auto_merge_on(m, &g.repo),
                    )
                })
                .collect();
            let roots = m.disagreed.clone();
            let baseline_rows = |lines: &[crate::logic::lanes::BaselineLine],
                                 name: &dyn Fn(&str) -> String|
             -> Vec<Row> {
                lines
                    .iter()
                    .map(|b| Row {
                        label: name(&b.name),
                        cells: vec![
                            share_text(b.reverted, b.settled),
                            share_text(b.reworked, b.settled),
                            b.pending.to_string(),
                        ],
                    })
                    .collect()
            };
            let baselines = m.baselines.clone().map(|b| {
                (
                    b.within_days,
                    baseline_rows(&b.lanes, &|n| lane_name(n).to_string()),
                    baseline_rows(&b.stations, &|n| station_name(n)),
                )
            });
            let baseline_head = |first: &str| -> Vec<String> {
                vec![
                    first.into(),
                    "Reverted".into(),
                    "Reworked".into(),
                    "Too recent".into(),
                ]
            };
            rsx! {
                Table {
                    head: vec!["Lane".into(), "Merged".into(), "Would auto-merge".into(), "Escaped".into(), "Disagreed".into()],
                    rows,
                    empty: "No lanes in this window.",
                }
                if let Some((within, lanes, stations)) = baselines {
                    p { class: "note",
                        "Within {within} days of each merge: reverted by a later request, or changed again by a later merge to the same files. A merge counts once its {within} days have passed."
                    }
                    Table { head: baseline_head("Lane"), rows: lanes, empty: "No merges in this window." }
                    Table { head: baseline_head("Station"), rows: stations, empty: "No merges in this window." }
                }
                if gates.is_empty() {
                    p { class: "note", "No repo has lane rules, so no repo has a gate for auto-merge." }
                }
                for (g , text , auto , on) in gates {
                    GateRow { key: "{g.repo}", gate: g, text, auto, on, reread: move |_| asked += 1 }
                }
                if !roots.is_empty() {
                    p { class: "note", "Merges that disagreed with their lane, newest first:" }
                    ul { class: "child-list",
                        for r in roots {
                            DisagreedRow { key: "{r.item}", root: r }
                        }
                    }
                }
            }
        }
    };
    rsx! {
        section { class: "surface span-12 lane-metrics",
            div { class: "row", span { class: "title", "Risk lanes" } }
            p { class: "note", "A merge disagreed with its lane when a review sent back a fix, a holdout failed, a person sent it back, it was the only merge before main went red, it was rolled back or reverted, or a person named it the cause of an incident. Escaped counts those incidents. Nothing merges by a lane unless a person turns auto-merge on." }
            {body}
        }
    }
}

/// Incidents from the log, newest first, each with the merges deployed to its environment
/// just before it started. A person picks the ones that caused it, or none of them.
#[component]
fn Incidents() -> Element {
    use crate::logic::incidents::{SHOWN, newest_first};
    let store: Store = use_context();
    let list = store
        .snap
        .read()
        .as_ref()
        .map(|s| newest_first(&s.incidents))
        .unwrap_or_default();
    let more = list.len().saturating_sub(SHOWN);
    rsx! {
        section { class: "surface span-12 incidents",
            div { class: "row", span { class: "title", "Incidents" } }
            if list.is_empty() {
                p { class: "note", "No incidents on the log. Ingest records them from PagerDuty, and a person can record any other." }
            }
            for i in list.into_iter().take(SHOWN) {
                IncidentBlock { key: "{i.source}-{i.id}", incident: i }
            }
            if more > 0 {
                p { class: "note", "{more} older incidents are not listed." }
            }
        }
    }
}

#[component]
fn IncidentBlock(incident: crate::logic::incidents::IncidentRow) -> Element {
    use crate::logic::incidents::{
        attribute_request, cause_text, heading, suspect_text, suspects_note, when_text,
    };
    let store: Store = use_context();
    let mut picked = use_signal(Vec::<String>::new);
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let now = crate::net::now_ms();
    let title_of = |id: &str| {
        app::item_now(store, id)
            .map(|r| r.title)
            .unwrap_or_else(|| id.to_owned())
    };
    let head = heading(&incident);
    let when = when_text(&incident, now);
    let cause = cause_text(&incident, &title_of);
    let note = suspects_note(&incident);
    let signed_in = app::signed_in(store).is_some();
    let busy = *sending.read();
    let none_ticked = picked.read().is_empty();
    let target = incident.clone();
    let send = move |roots: Vec<String>| {
        let r = attribute_request(&target, &roots);
        sending.set(true);
        said.set(None);
        spawn(async move {
            match app::feature_send(store, r).await {
                Ok(_) => said.set(Some("Saved.".into())),
                Err((why, _)) => said.set(Some(why)),
            }
            sending.set(false);
        });
    };
    let mut confirm = send.clone();
    let mut none = send;
    let suspects = incident.suspects.roots.clone();
    let started = incident.started_ms;
    rsx! {
        div { class: "incident",
            p { class: "metrics-lead",
                if let Some(u) = incident.url.clone() {
                    a { href: "{u}", target: "_blank", rel: "noopener noreferrer", "{head}" }
                } else {
                    "{head}"
                }
            }
            p { class: "note", "{when}" }
            if let Some(c) = cause {
                p { class: "metrics-note", "{c}" }
            }
            p { class: "note", "{note}" }
            if !suspects.is_empty() {
                ul { class: "child-list",
                    for s in suspects {
                        li { key: "{s.item}",
                            label {
                                input {
                                    r#type: "checkbox",
                                    disabled: !signed_in || busy,
                                    checked: picked.read().contains(&s.item),
                                    onchange: {
                                        let id = s.item.clone();
                                        move |e: Event<FormData>| {
                                            let mut p = picked.write();
                                            p.retain(|x| *x != id);
                                            if e.checked() {
                                                p.push(id.clone());
                                            }
                                        }
                                    },
                                }
                                " {s.title} "
                            }
                            span { class: "child-holder", "{suspect_text(&s, started)}" }
                        }
                    }
                }
            }
            if signed_in {
                div { class: "row",
                    button {
                        class: "btn small",
                        r#type: "button",
                        disabled: busy || none_ticked,
                        onclick: move |_| confirm(picked.read().clone()),
                        "Confirm cause"
                    }
                    button {
                        class: "btn small",
                        r#type: "button",
                        disabled: busy,
                        onclick: move |_| none(Vec::new()),
                        "None of these"
                    }
                }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}

#[component]
fn DisagreedRow(root: crate::logic::lanes::DisagreedRoot) -> Element {
    let store: Store = use_context();
    let title = app::item_now(store, &root.item)
        .map(|r| r.title)
        .unwrap_or_else(|| root.item.clone());
    let id = root.item.clone();
    let signals = root_signals(&root);
    let lane = lane_name(&root.lane).to_string();
    rsx! {
        li {
            span { class: "child-kind", "{lane}" }
            button {
                r#type: "button",
                class: "btn small",
                "data-id": "{root.item}",
                onclick: move |_| app::open_item(store, Some(id.clone())),
                "{title}"
            }
            span { class: "child-holder", "{signals}" }
        }
    }
}

/// One repo's gate line, its auto-merge in words, and the switch: on only through an open gate.
#[component]
fn GateRow(
    gate: GateLine,
    text: String,
    auto: Option<String>,
    on: bool,
    reread: EventHandler<()>,
) -> Element {
    let store: Store = use_context();
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let signed_in = app::signed_in(store).is_some();
    let can = signed_in && (on || gate.open);
    let busy = *sending.read();
    let flip = move |_| {
        let r = auto_merge_request(&gate, !on);
        sending.set(true);
        said.set(None);
        spawn(async move {
            match app::feature_send(store, r).await {
                Ok(_) => reread.call(()),
                Err((why, _)) => said.set(Some(why)),
            }
            sending.set(false);
        });
    };
    rsx! {
        div { class: "gate-row",
            p { class: "metrics-note", "{text}" }
            if let Some(a) = auto {
                p { class: "note", "{a}" }
            }
            if can {
                button {
                    class: "btn small",
                    r#type: "button",
                    disabled: busy,
                    onclick: flip,
                    if on { "Turn auto-merge off" } else { "Turn auto-merge on" }
                }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}
