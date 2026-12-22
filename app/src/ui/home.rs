//! Home in the specimen's order: the two figures the page is about and two stat cards, what
//! holds work back, the open work by stage, then who waits and what looks stuck.

use dioxus::prelude::*;

use super::charts::{
    AgeBar, AgingChart, BarGradient, Donut, FLOW_STACK, FlowChart, Gauge, Slice, band_series,
};
use super::{NoLog, Top};
use crate::app::{self, Auth, Conn, Overlay, Store};
use crate::logic::card::lead;
use crate::logic::charts::{AGING_DOTS, FLOW_MIN_DAYS, aging_points, cap_aging, flow_window};
use crate::logic::home::{
    FLEET_TOP, QUEUE_TOP, STUCK_TOP, fix_main_request, fleet, flow_segments, next_up, queue_top,
    red_mains, restart_request, root_blockers, stoppable_repos, stopped_lines, stopped_text,
    stuck_items, wait_summary,
};
use crate::logic::metrics::{AgeTone, baselines, binding_stage, dur, slowest_stage};
use crate::logic::moving::{ChainRow, Inputs, RowState, diagnose, first_problem};
use crate::logic::plain::plain;
use crate::logic::plural;
use crate::logic::seen::{SinceEntry, since_last, since_text};
use crate::logic::stages::stage_label;
use crate::logic::system::{FlagTo, system_health};
use crate::logic::views::View;
use crate::logic::writes::{LINE_FORMAT, log_takes};

/// `2d 4h` as number and unit pairs, so the units can be drawn small beside the figures.
pub fn units(d: &str) -> Vec<(String, String)> {
    d.split(' ')
        .map(|part| {
            let split = part
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(part.len());
            (part[..split].to_string(), part[split..].to_string())
        })
        .collect()
}

#[component]
fn Big(text: String) -> Element {
    let parts = units(&text);
    let figure = parts.iter().all(|(n, _)| !n.is_empty());
    rsx! {
        div { class: "big",
            if figure {
                for (n , u) in parts {
                    "{n}"
                    span { class: "unit", "{u}" }
                }
            } else {
                "{text}"
            }
        }
    }
}

/// One row of "Oldest in each stage".
struct AgeRow {
    stage: &'static str,
    label: String,
    n: usize,
    fill: Option<f64>,
    past: bool,
    p50: Option<f64>,
    what: String,
    binding: bool,
}

struct Line {
    key: String,
    reference: String,
    title: String,
    why: Option<String>,
    chip: Option<(Option<&'static str>, String)>,
}

#[component]
pub fn Home() -> Element {
    let store: Store = use_context();
    // The viewer's last-seen mark, read once the log has caught up and kept until the key moves.
    use_effect(move || {
        let _ = (store.conn.read(), store.snap.read(), store.auth.read());
        let _ = (store.tracker.read(), store.host.read(), store.room.read());
        app::resolve_seen(store);
    });
    let conn = store.conn.read().clone();
    let Some(s) = store.snap.read().clone() else {
        let waiting = matches!(
            conn,
            Conn::Loading { .. } | Conn::Retrying { .. } | Conn::Live | Conn::Fixture
        );
        return rsx! {
            Top { title: "Home", sub: if waiting { "Reading the log." } else { "No log to show yet." } }
            if !waiting {
                NoLog { conn }
            }
        };
    };
    let now = *store.now.read();
    let waiting = store.waiting.read();
    let items = &s.items;
    let base = baselines(&s.stage_times);
    let open = items
        .iter()
        .filter(|i| i.stage != "done" && i.stage != "closed")
        .count();
    let count = |stage: &str| items.iter().filter(|i| i.stage == stage).count();
    let waits = wait_summary(items, &waiting);
    let blocked = count("blocked");
    let sub = format!(
        "{} open: {} on a person, {} held back by other work.",
        plural(open, "item is", "items are"),
        plural(waits.waiting, "waits", "wait"),
        blocked
    );

    // The figure the page is about: the stage furthest past its own usual time.
    let (slow_label, slow_big, slow_foot) = match slowest_stage(items, now, &base) {
        _ if base.is_empty() => (
            "Slowest to move".to_string(),
            "—".to_string(),
            "Too little finished work yet to know each stage's usual time.".to_string(),
        ),
        Some(w) => (
            format!("Slowest to move: {}", stage_label(&w.stage)),
            dur(w.oldest),
            format!("Its oldest item is past the team's p85 of {}.", dur(w.p85)),
        ),
        None => (
            "Slowest to move".to_string(),
            "On time".to_string(),
            "No stage is past its usual time.".to_string(),
        ),
    };
    let wait_age = waits
        .oldest
        .and_then(|i| i.waiting_ms.or(i.stage_since_ms))
        .map(|t| (now - t).max(0.0));
    let (wait_big, wait_foot) = match (waits.oldest, wait_age) {
        (Some(i), Some(a)) => (
            dur(a),
            format!(
                "{} now. The oldest is {}.",
                plural(waits.waiting, "item waits", "items wait"),
                lead(i)
            ),
        ),
        (Some(_), None) => (
            "—".to_string(),
            plural(waits.waiting, "item waits", "items wait"),
        ),
        _ => ("None".to_string(), "Nothing waits on a person.".to_string()),
    };

    let stopped = stopped_lines(&s.lines);
    let can_stop = app::signed_in(store).is_some()
        && log_takes(items, LINE_FORMAT)
        && !stoppable_repos(items, &s.mains, &s.lines).is_empty();
    let mains = &s.mains;
    let red = red_mains(mains);
    let green = mains.iter().filter(|m| m.state == "green").count();

    let mut holding: Vec<Line> = red
        .iter()
        .map(|m| Line {
            key: format!("main:{}", m.repo),
            reference: m.repo.clone(),
            title: format!(
                "Default branch is red{}",
                m.check
                    .as_deref()
                    .map(|c| format!(", {c} failed"))
                    .unwrap_or_default()
            ),
            why: Some("Merges into this repo wait until it is green again.".into()),
            chip: Some((Some("bad"), "Red".into())),
        })
        .collect();
    holding.extend(root_blockers(items, 5).into_iter().map(|i| Line {
        key: i.id.clone(),
        reference: lead(i),
        title: i.title.clone(),
        why: Some(format!(
            "Waits on nothing itself; finishing it frees {}.",
            plural(i.holds_up.unwrap_or(0) as usize, "item", "items")
        )),
        chip: Some((None, format!("Holds up {}", i.holds_up.unwrap_or(0)))),
    }));

    let segments = flow_segments(items, now, &base);
    let seg = |stage: &str| {
        segments
            .iter()
            .find(|g| g.stage == stage)
            .map_or(0, |g| g.count)
    };
    let slices = vec![
        Slice {
            series: 1,
            label: "Triage".into(),
            n: seg("triage"),
        },
        Slice {
            series: 2,
            label: "Ready".into(),
            n: seg("ready"),
        },
        Slice {
            series: 3,
            label: "Working".into(),
            n: seg("held"),
        },
        Slice {
            series: 4,
            label: "In review".into(),
            n: seg("in_review"),
        },
        Slice {
            series: 5,
            label: "Needs you".into(),
            n: seg("needs_you"),
        },
        Slice {
            series: 6,
            label: "Other".into(),
            n: seg("proposed") + seg("blocked"),
        },
    ];
    let charted: usize = slices.iter().map(|s| s.n).sum();
    // While review is full the agents are paused, and the line says so.
    let paused = {
        let _ = (store.auth.read(), store.tracker.read());
        app::signed_in(store).is_some()
    } && crate::logic::header::review_full(&s.review_load, *store.review_limit.read())
        .is_some();
    let binding = binding_stage(items, now, &base, paused);

    let p85_wait = s.wait_on_person.as_ref().and_then(|w| w.p85_ms);
    let viewer = {
        let _ = (store.auth.read(), store.tracker.read());
        app::signed_in(store)
    };
    let since: Vec<SinceEntry> = match (&viewer, &*store.seen.read()) {
        (Some(_), Some((_, mark))) => since_last(items, mark),
        _ => Vec::new(),
    };
    let mine = viewer
        .as_deref()
        .map(|v| queue_top(items, Some(v), &waiting, QUEUE_TOP));
    let next = match (&mine, viewer.as_deref()) {
        (Some(q), Some(v)) if q.total == 0 => next_up(items, Some(v), now)
            .map(|(i, why)| (i.id.clone(), lead(i), plain(&i.title), why)),
        _ => None,
    };
    let mine_ids: Vec<String> = mine
        .as_ref()
        .map(|q| q.top.iter().map(|i| i.id.clone()).collect())
        .unwrap_or_default();
    let mine_more = mine.as_ref().map_or(0, |q| q.more);
    let mine_total = mine.as_ref().map_or(0, |q| q.total);
    let queue = queue_top(items, None, &waiting, QUEUE_TOP);
    let queue_lines: Vec<Line> = queue
        .top
        .iter()
        .map(|i| {
            let age = i
                .waiting_ms
                .or(i.stage_since_ms)
                .map(|t| (now - t).max(0.0));
            let past = matches!((age, p85_wait), (Some(a), Some(p)) if a > p);
            Line {
                key: i.id.clone(),
                reference: lead(i),
                title: i.title.clone(),
                why: crate::logic::inbox::inbox_kind(i)
                    .map(|k| k.label().trim_end_matches('s').to_string()),
                chip: age.map(|a| {
                    (
                        past.then_some("bad"),
                        if past {
                            format!("{}, past p85", dur(a))
                        } else {
                            dur(a)
                        },
                    )
                }),
            }
        })
        .collect();

    let agents = fleet(&s.workers, items, now);
    let working = agents.iter().filter(|a| a.working).count();
    let agent_lines: Vec<Line> = agents
        .iter()
        .take(FLEET_TOP)
        .map(|a| {
            let (title, why) = match &a.hold {
                Some(h) => (
                    format!(
                        "{}{}",
                        h.title.clone().unwrap_or_else(|| h.item.clone()),
                        if h.attempt > 1 {
                            format!(", attempt {}", h.attempt)
                        } else {
                            String::new()
                        }
                    ),
                    a.beat.as_ref().map(|b| b.text.clone()),
                ),
                None => ("Idle".to_string(), a.beat.as_ref().map(|b| b.text.clone())),
            };
            Line {
                key: a.name.clone(),
                reference: a.name.clone(),
                title,
                why,
                chip: a
                    .beat
                    .as_ref()
                    .filter(|b| b.silent)
                    .map(|_| (Some("watch"), "Silent".to_string())),
            }
        })
        .collect();

    let stuck = stuck_items(items, now, &base);
    let stuck_lines: Vec<Line> = stuck
        .iter()
        .take(STUCK_TOP)
        .map(|l| Line {
            key: l.id.clone(),
            reference: l.lead.clone(),
            title: l.title.clone(),
            why: Some(l.why.join("; ")),
            chip: Some((None, stage_label(&l.stage))),
        })
        .collect();

    let ages: Vec<AgeRow> = segments
        .iter()
        .map(|g| {
            let what = match (g.oldest, g.base) {
                (Some(o), Some(b)) => format!("{} of p85 {}", dur(o), dur(b.p85)),
                (Some(o), None) => dur(o),
                (None, _) if g.count == 0 => "Empty".into(),
                (None, _) => "No age".into(),
            };
            let p50 = g
                .base
                .filter(|b| b.p85 > 0.0)
                .map(|b| (b.p50 / b.p85).min(1.0));
            AgeRow {
                stage: g.stage,
                label: g.label.clone(),
                n: g.count,
                fill: g.fill,
                past: g.tone == Some(AgeTone::P85),
                p50,
                what,
                binding: g.binding,
            }
        })
        .collect();

    // Who may take what is the tracker's answer; signed out, the page has none, so Match is
    // unknown. Feature rows are read for a signed-in person only, as the TypeScript page does.
    let signed_in = matches!(*store.auth.read(), Auth::SignedIn { .. });
    let eligibility = store.eligibility.read().clone().filter(|_| signed_in);
    let chain = diagnose(&Inputs {
        items,
        sources: &s.sources,
        workers: &s.workers,
        eligibility: eligibility.as_ref(),
        now,
    });
    let first = first_problem(&chain).map(|d| d.text.clone());
    // The #596 way out, for one project at a time: the waiting issues get the triage `admit`
    // would have queued.
    let project = store.project.read().clone();
    let can_queue = signed_in
        && store.tracker.read().is_some()
        && project
            .as_deref()
            .is_some_and(|p| p != crate::logic::projects::UNASSIGNED);
    let features: &[crate::model::FeatureSpecRow] = if signed_in { &s.features } else { &[] };
    let system = system_health(&s.sources, &s.workers, now, features);
    let (aging, hidden) = cap_aging(aging_points(items, now, &base), AGING_DOTS);
    let aging_known = aging.iter().any(|g| g.base.is_some());
    let (flow, plot) = flow_window(s.flow.as_ref());
    // The legend reads top band first, as the bars stack, with each band's count now.
    let legend: Vec<(usize, &str, u32)> = flow
        .as_ref()
        .and_then(|f| f.days.last())
        .map(|d| {
            FLOW_STACK
                .iter()
                .enumerate()
                .rev()
                .map(|(k, (name, stages))| {
                    let n = stages
                        .iter()
                        .map(|st| crate::logic::charts::count(d, st))
                        .sum();
                    (k, *name, n)
                })
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        BarGradient {}
        Top { title: "Home", sub }
        if !since.is_empty() {
            Since { entries: since }
        }
        div { class: "grid",
            section { class: "surface hero span-3", "data-hero": "primary",
                div { class: "label", "{slow_label}" }
                Big { text: slow_big }
                div { class: "foot", "{slow_foot}" }
            }
            section { class: "surface hero span-3", "data-hero": "secondary",
                div { class: "label", "Longest wait on a person" }
                Big { text: wait_big }
                div { class: "foot", "{wait_foot}" }
            }
            section { class: "surface span-3",
                div { class: "row",
                    span { class: "title", "Open work" }
                    span { class: "chip", "{count(\"held\")} with agents" }
                }
                div { class: "num", "{open}" }
                div { class: "tiles",
                    div { class: "tile",
                        div { class: "k", "In review" }
                        div { class: "v", "{waits.in_review}" }
                    }
                    div { class: "tile",
                        div { class: "k", "Blocked" }
                        div { class: "v", "{blocked}" }
                    }
                }
            }
            section { class: "surface span-3",
                div { class: "row",
                    span { class: "title", "Default branches green" }
                    if !red.is_empty() {
                        span { class: "chip", "data-tone": "bad", "{red.len()} red" }
                    } else if !mains.is_empty() {
                        span { class: "chip", "data-tone": "ok", "All green" }
                    }
                }
                if mains.is_empty() {
                    p { class: "empty", "No default branch has reported a check yet." }
                } else {
                    Gauge { good: green, total: mains.len(), aria: format!("{green} of {} default branches green", mains.len()) }
                    div { class: "legend center",
                        span { i { class: "dot ok", aria_hidden: "true" } "{green} green" }
                        span { i { class: "dot bad", aria_hidden: "true" } "{red.len()} red" }
                    }
                }
                if can_stop {
                    button {
                        class: "btn small ghost",
                        r#type: "button",
                        onclick: move |_| {
                            let mut store = store;
                            store.overlay.set(Overlay::StopLine);
                        },
                        "Stop a line"
                    }
                }
            }

            for l in stopped.iter() {
                StoppedLine { key: "{l.target.repo}", line: (*l).clone() }
            }
            for m in red.iter().filter(|m| m.fix_ask || m.open_fix.is_some()) {
                RedMain { key: "red-{m.source}-{m.repo}", main: (*m).clone() }
            }

            if !holding.is_empty() {
                section { class: "surface span-12 alert",
                    p { class: "title", "Holding work back" }
                    p { class: "note", "Fix these first: each one stops other work from moving." }
                    Rows { lines: holding }
                }
            }

            section { class: "surface span-5",
                p { class: "title", "Open work by stage" }
                p { class: "note", "{plural(charted, \"item\", \"items\")}, children counted with their parent" }
                Donut { slices, label: "Open" }
            }
            section { class: "surface span-7",
                p { class: "title", "Oldest in each stage" }
                p { class: "note", "{binding}" }
                div { class: "ages",
                    for r in ages {
                        div { key: "{r.stage}", class: "age", "data-binding": if r.binding { Some("true") } else { None },
                            span { class: "stage", "{r.label}" }
                            span { class: "n", "{r.n}" }
                            AgeBar { fill: r.fill, past: r.past, p50: r.p50 }
                            span { class: "what", "{r.what}" }
                        }
                    }
                }
                div { class: "legend",
                    span { "Bar: oldest item against the stage's p85. Tick: p50." }
                }
            }

            section { class: "surface span-7",
                div { class: "row head",
                    div {
                        p { class: "title", if first.is_some() { "Why nothing is moving" } else { "Source to worker" } }
                        p { class: "note", "Each step from a source to a working agent, checked in order" }
                    }
                }
                if let Some(t) = &first {
                    p { class: "first", "{t}" }
                }
                ol { class: "chain",
                    for r in chain {
                        li { key: "{r.row.name()}", class: "step", "data-state": r.state.name(),
                            span { class: "mark", "aria-hidden": "true",
                                match r.state {
                                    RowState::Ok => "✓",
                                    RowState::Fail => "▲",
                                    RowState::Skipped => "·",
                                    RowState::Unknown => "○",
                                }
                            }
                            span { class: "name", "{r.row.name()}" }
                            span { class: "text",
                                if r.state == RowState::Skipped {
                                    "Not looked at until the problem above is fixed."
                                } else {
                                    "{r.text}"
                                }
                            }
                            if !r.counts.is_empty() {
                                span { class: "counts",
                                    for c in r.counts {
                                        a {
                                            key: "{c.label}",
                                            href: "?{crate::logic::projects::project_to_search(&c.search, project.as_deref())}",
                                            onclick: move |e: MouseEvent| {
                                                let m = e.modifiers();
                                                if m.ctrl() || m.meta() || m.shift() {
                                                    return;
                                                }
                                                e.prevent_default();
                                                app::open_search(store, &c.search);
                                            },
                                            "{c.n} {c.label}"
                                        }
                                    }
                                }
                            }
                            if r.row == ChainRow::Admission && r.state == RowState::Fail && can_queue {
                                button {
                                    class: "btn small ghost step-more",
                                    r#type: "button",
                                    onclick: move |_| { let mut o = store.overlay; o.set(app::Overlay::QueueTriage) },
                                    "Queue triage for existing issues \u{2192}"
                                }
                            }
                            if r.row == ChainRow::Start && matches!(r.state, RowState::Fail | RowState::Unknown) {
                                span { class: "hint", "Start agents from the Workers view or `kbl-mcp supervise`." }
                            }
                        }
                    }
                }
            }
            section { class: "surface span-5",
                div { class: "row head",
                    div {
                        p { class: "title", "System" }
                        p { class: "note", "Sources, agent tokens and published specs, from recorded times only" }
                    }
                    if !system.flags.is_empty() {
                        span { class: "chip", "data-tone": "watch", "{system.flags.len()} to check" }
                    }
                }
                if system.flags.is_empty() {
                    p { class: "quiet", "data-state": if system.all_reported { "ok" } else { "pending" },
                        span { class: "mark", "aria-hidden": "true", if system.all_reported { "✓" } else { "○" } }
                        match &system.quiet {
                            Some(q) => rsx! { "{q}" },
                            None => rsx! { "No source has imported anything yet." },
                        }
                    }
                } else {
                    div { class: "rows",
                        for f in system.flags {
                            div { key: "{f.kind.name()}:{f.subject}", class: "line",
                                span { class: "flag", span { class: "mark", "aria-hidden": "true", "▲" } "{plain(&f.text)}" }
                                match f.to {
                                    FlagTo::Sources => rsx! { span { class: "chip", "Sources" } },
                                    FlagTo::Workers => rsx! { span { class: "chip", "Workers" } },
                                    FlagTo::Feature => rsx! {
                                        a {
                                            class: "chip",
                                            href: super::features::feature_href(Some(&f.subject)),
                                            onclick: {
                                                let id = f.subject.clone();
                                                move |e: MouseEvent| super::features::go(store, &e, Some(id.clone()))
                                            },
                                            "Feature"
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
            }

            if viewer.is_some() {
                Queue { ids: mine_ids, more: mine_more, total: mine_total, next }
            } else {
            section { class: "surface span-7",
                div { class: "row head",
                    div {
                        p { class: "title", "Waiting on people" }
                        p { class: "note", "Oldest first, everyone's queue" }
                    }
                    span { class: "chip", "{queue.total} waiting" }
                }
                if queue_lines.is_empty() {
                    p { class: "empty", "Nothing waits on a person." }
                } else {
                    Rows { lines: queue_lines }
                }
                div { class: "btns",
                    button {
                        class: "btn primary",
                        r#type: "button",
                        onclick: move |_| app::open_view(store, View::Inbox),
                        if queue.more > 0 { "Open Needs you, {queue.more} more" } else { "Open Needs you" }
                    }
                }
            }
            }
            section { class: "surface span-5",
                div { class: "row head",
                    div {
                        p { class: "title", "Agents now" }
                        p { class: "note", "{working} working, {agents.len() - working} idle" }
                    }
                }
                if agent_lines.is_empty() {
                    p { class: "empty", "No agent is running." }
                } else {
                    Rows { lines: agent_lines }
                }
            }

            super::features::FeatureLights {}

            section { class: "surface span-12",
                div { class: "row head",
                    div {
                        p { class: "title", "Looks stuck" }
                        p { class: "note", "From what was recorded: many attempts, a quiet hold past its stage's p85, or rework not done" }
                    }
                    if stuck.len() > STUCK_TOP {
                        span { class: "chip", "{stuck.len() - STUCK_TOP} more" }
                    }
                }
                if stuck_lines.is_empty() {
                    p { class: "empty", "Nothing looks stuck." }
                } else {
                    Rows { lines: stuck_lines }
                }
            }

            section { class: "surface span-7",
                p { class: "title", "Aging work" }
                p { class: "note", "Each open item by stage, higher is older. Dashed lines mark the stage's own p50 and p85 once it has history." }
                if open == 0 {
                    p { class: "empty", "No open work." }
                } else {
                    AgingChart { stages: aging, hidden }
                    if !aging_known {
                        p { class: "empty", "No stage history yet, so there are no p50 or p85 lines. They appear once items have moved between stages." }
                    }
                    div { class: "legend",
                        span { class: "key", "data-tone": "ok", "● within p50" }
                        span { class: "key", "data-tone": "p50", "▲ past p50" }
                        span { class: "key", "data-tone": "p85", "◆ past p85" }
                        span { class: "key", "data-tone": "none", "○ no history yet" }
                        if hidden > 0 {
                            span { "The {hidden} youngest are not drawn." }
                        }
                    }
                }
            }
            section { class: "surface span-5",
                p { class: "title", "Cumulative flow, 14 days" }
                p { class: "note", "Open items per stage, one bar a day; the right bar is now" }
                match (&flow, plot) {
                    (Some(f), true) => rsx! { FlowChart { flow: f.clone() } },
                    (Some(f), false) if !f.days.is_empty() => rsx! {
                        p { class: "empty", "Collecting history: {plural(f.days.len(), \"day\", \"days\")} so far. The chart appears at {FLOW_MIN_DAYS} days." }
                    },
                    _ => rsx! { p { class: "empty", "No stage history yet." } },
                }
                if !legend.is_empty() {
                    div { class: "legend",
                        for (k , name , n) in legend {
                            span { key: "{k}", class: "s{band_series(k)}",
                                i { class: "dot", "aria-hidden": "true" }
                                "{name} {n}"
                            }
                        }
                    }
                }
                if flow.as_ref().is_some_and(|f| f.partial) {
                    p { class: "note", "The log kept too few stage times to cover every day, so the earliest may undercount." }
                }
            }

            super::tail::Tail {}
        }
    }
}

/// What moved since the viewer last dismissed: new questions, red checks, merges and done
/// items, each a link to the item.
#[component]
fn Since(entries: Vec<SinceEntry>) -> Element {
    let store: Store = use_context();
    let n = entries.len();
    rsx! {
        section { class: "surface since", aria_labelledby: "home-since-title",
            div { class: "row head",
                div {
                    p { class: "title", id: "home-since-title", "Since you were last here "
                        span { class: "count", "{n}" }
                    }
                    p { class: "note", "Kept on this device only. Dismiss moves it forward." }
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| app::dismiss_seen(store),
                    "Dismiss"
                }
            }
            ul { class: "since-list",
                for e in entries {
                    li { key: "{e.item}:{e.kind.key()}",
                        button {
                            class: "since-link",
                            r#type: "button",
                            "data-kind": e.kind.key(),
                            onclick: {
                                let id = e.item.clone();
                                move |_| app::open_item(store, Some(id.clone()))
                            },
                            "{plain(&since_text(&e))}"
                        }
                    }
                }
            }
        }
    }
}

/// The signed-in viewer's own queue, oldest first, each item answerable where it stands; or,
/// with nothing waiting, what is likely to need them next.
#[component]
fn Queue(
    ids: Vec<String>,
    more: usize,
    total: usize,
    next: Option<(String, String, String, String)>,
) -> Element {
    let store: Store = use_context();
    let snap = store.snap.read().clone();
    let rows: Vec<crate::model::ItemRow> = snap
        .map(|s| {
            ids.iter()
                .filter_map(|id| s.items.iter().find(|i| &i.id == id).cloned())
                .collect()
        })
        .unwrap_or_default();
    rsx! {
        section { class: "surface span-7 home-queue", aria_labelledby: "home-queue-title",
            div { class: "row head",
                div {
                    p { class: "title", id: "home-queue-title", "Needs you" }
                    if total > 0 {
                        p { class: "note", "Oldest first. Number keys press a row's buttons." }
                    }
                }
                if total > 0 {
                    span { class: "chip", "{total} waiting" }
                }
            }
            if total == 0 {
                div { class: "clear",
                    span { class: "clear-mark", aria_hidden: "true", "✓" }
                    div {
                        p { class: "clear-title", "You're clear." }
                        match next {
                            Some((id, reference, title, why)) => rsx! {
                                p { class: "note",
                                    "Next likely to need you: "
                                    button {
                                        class: "link",
                                        r#type: "button",
                                        onclick: move |_| app::open_item(store, Some(id.clone())),
                                        "{reference} {title}"
                                    }
                                    ". {why}."
                                }
                            },
                            None => rsx! { p { class: "note", "Nothing is heading your way yet." } },
                        }
                    }
                }
            } else {
                ul { class: "home-queue-list",
                    for i in rows {
                        li {
                            key: "{i.id}",
                            class: "inbox-item home-queue-item",
                            "data-id": "{i.id}",
                            onkeydown: {
                                let id = i.id.clone();
                                move |e: KeyboardEvent| super::inbox::digit(store, &id, e)
                            },
                            button {
                                class: "queue-row",
                                r#type: "button",
                                onclick: {
                                    let id = i.id.clone();
                                    move |_| app::open_item(store, Some(id.clone()))
                                },
                                code { class: "ref", "{lead(&i)}" }
                                span { class: "queue-title", "{plain(&i.title)}" }
                                if let Some(k) = crate::logic::inbox::inbox_kind(&i) {
                                    span { class: "why", "{k.label().trim_end_matches('s')}" }
                                }
                            }
                            super::inbox::Strip { item: i.clone() }
                        }
                    }
                }
                div { class: "btns",
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| app::open_view(store, View::Inbox),
                        if more > 0 { "{more} more in Needs you" } else { "Open Needs you" }
                    }
                }
            }
        }
    }
}

#[component]
fn Rows(lines: Vec<Line>) -> Element {
    rsx! {
        div { class: "rows",
            for l in lines.into_iter().map(Line::plain) {
                div { key: "{l.key}", class: if l.why.is_some() { "line two" } else { "line" },
                    div { class: "stack",
                        div { class: "what",
                            code { class: "ref", "{l.reference}" }
                            span { "{l.title}" }
                        }
                        if let Some(w) = &l.why {
                            span { class: "why", "{w}" }
                        }
                    }
                    if let Some((tone, text)) = &l.chip {
                        span { class: "chip", "data-tone": *tone, "{text}" }
                    }
                }
            }
        }
    }
}

impl Line {
    /// Titles and ids come from records anyone can write: shown without control or direction characters.
    fn plain(self) -> Self {
        Line {
            reference: plain(&self.reference),
            title: plain(&self.title),
            why: self.why.map(|w| plain(&w)),
            ..self
        }
    }
}

impl PartialEq for Line {
    fn eq(&self, o: &Self) -> bool {
        (
            &self.key,
            &self.reference,
            &self.title,
            &self.why,
            &self.chip,
        ) == (&o.key, &o.reference, &o.title, &o.why, &o.chip)
    }
}

impl Clone for Line {
    fn clone(&self) -> Self {
        Line {
            key: self.key.clone(),
            reference: self.reference.clone(),
            title: self.title.clone(),
            why: self.why.clone(),
            chip: self.chip.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_split_into_figures_and_units() {
        assert_eq!(
            units("2d 4h"),
            vec![("2".into(), "d".into()), ("4".into(), "h".into())]
        );
        assert_eq!(units("45s"), vec![("45".into(), "s".into())]);
        assert!(units("On time").iter().any(|(n, _)| n.is_empty()));
    }
}

/// A red default branch: the fix that is open for it, or the way to have an agent fix it.
#[component]
fn RedMain(main: crate::model::MainRow) -> Element {
    let store: Store = use_context();
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let signed_in = app::signed_in(store).is_some();
    let busy = *sending.read();
    let repo = main.repo.clone();
    let failed = main
        .check
        .as_deref()
        .map(|c| format!("{c} failed. "))
        .unwrap_or_default();
    let field = format!("home-fix-{}", repo.replace('/', "-"));
    let ask = main.fix_ask;
    let open = main.open_fix.clone();
    let send = move |note: String| {
        let r = fix_main_request(&main, &note);
        sending.set(true);
        said.set(None);
        spawn(async move {
            if let Err((why, _)) = app::feature_send(store, r).await {
                said.set(Some(why));
            }
            sending.set(false);
        });
    };
    rsx! {
        section { class: "surface span-12 alert",
            p { class: "title", "The default branch of {repo} is red" }
            p { class: "note", "{failed}Merges into this repo wait until it is green again." }
            if let Some(f) = open {
                super::actions::OpenFix { fix: f }
            }
            if ask && signed_in {
                super::actions::FixForm { field, busy, onsend: send }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}

/// A stopped line, above everything else on Home: why, what waits, the item that fixes it,
/// and Restart for a person who knows the cause is gone.
#[component]
fn StoppedLine(line: crate::model::LineRow) -> Element {
    let store: Store = use_context();
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let text = stopped_text(&line);
    let fix = line.stop.as_ref().and_then(|s| s.fix.clone());
    let fix_title = fix
        .as_deref()
        .and_then(|f| app::item_now(store, f))
        .map(|r| r.title);
    let signed_in = app::signed_in(store).is_some();
    let busy = *sending.read();
    let repo = line.target.repo.clone();
    let restart = move |_| {
        let r = restart_request(&line);
        sending.set(true);
        said.set(None);
        spawn(async move {
            if let Err((why, _)) = app::feature_send(store, r).await {
                said.set(Some(why));
            }
            sending.set(false);
        });
    };
    rsx! {
        section { class: "surface span-12 alert", role: "status",
            p { class: "title", "Line stopped on {repo}" }
            p { class: "note", "{text}" }
            if let Some(f) = fix {
                p { class: "note",
                    "Fixing: "
                    button {
                        class: "btn small link-like",
                        r#type: "button",
                        onclick: move |_| app::open_item(store, Some(f.clone())),
                        "{fix_title.clone().unwrap_or_else(|| \"the fix\".into())}"
                    }
                }
            }
            if signed_in {
                button {
                    class: "btn small",
                    r#type: "button",
                    disabled: busy,
                    onclick: restart,
                    if busy { "Restarting" } else { "Restart the line" }
                }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}
