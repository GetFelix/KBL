//! The Workers page: each supervisor with the workers it started, what each holds now, how the
//! ones that ended ended, and a stop for one worker or for a whole group; above them, each
//! supervisor's pool and a request to start or stop it. Everything shown is a recorded field of
//! `worker_started`, `worker_stopped`, `worker_finished` or `worker_alive`, of the hold, or the
//! tracker's answer about pools. A page in the Team section, like Metrics and Spend, rather than
//! the TypeScript dashboard's dialog.

use std::collections::BTreeMap;

use dioxus::prelude::*;

use super::Top;
use super::panel::ItemLink;
use crate::app::{self, Conn, Store};
use crate::logic::activity::since;
use crate::logic::card::beat;
use crate::logic::pools::{PoolRow, PoolTone, pool_status, pools_for, refused_text, request_count};
use crate::logic::workers::{
    Group, WorkerLine, WorkerState, groups, launch_text, live_count, live_names, summary,
    workers_noun,
};
use crate::net;
use crate::tracker::Outcome;

/// How often the open page reads the pools again, so Requested turns into Acknowledged and the
/// counts.
const POOLS_EVERY_MS: u32 = 3_000;

/// Stop state shared by every stop on the page: the group whose Stop all waits for its second
/// press (`*` for every group), the last outcome, and whether stops are running.
#[derive(Clone, Copy, PartialEq)]
struct Stops {
    confirming: Signal<Option<String>>,
    message: Signal<String>,
    busy: Signal<bool>,
}

impl Stops {
    fn run(mut self, store: Store, names: Vec<String>, what: String) {
        if *self.busy.peek() || names.is_empty() {
            return;
        }
        self.busy.set(true);
        self.confirming.set(None);
        self.message.set(format!("Stopping {what}..."));
        spawn(async move {
            let why = app::stop_workers(store, names).await;
            self.busy.set(false);
            self.message
                .set(why.unwrap_or_else(|| format!("Stopped {what}.")));
        });
    }
}

#[component]
pub fn Workers() -> Element {
    let store: Store = use_context();
    let stops = Stops {
        confirming: use_signal(|| None),
        message: use_signal(String::new),
        busy: use_signal(|| false),
    };
    let can_stop = store.tracker.read().is_some();
    let now = *store.now.read();
    let loading = matches!(*store.conn.read(), Conn::Loading { .. });
    let snap = store.snap.read().clone();
    let top = rsx! {
        Top {
            title: "Workers".to_string(),
            sub: "Each supervisor, the workers it started and what each holds now. Start or stop a pool, or stop one worker.".to_string(),
        }
    };
    // Workers of a log still being read would be a partial list, so the page waits for live.
    let Some(snap) = snap.filter(|_| !loading) else {
        return rsx! {
            {top}
            section { class: "surface later",
                p { class: "title", "No workers yet" }
                p { class: "note", "Still reading the history. Workers appear when it is loaded." }
            }
        };
    };
    let gs = groups(&snap.workers, &snap.items);
    let started = snap.workers.len();
    let live = live_count(&gs);
    let holding = gs
        .iter()
        .flat_map(|g| &g.workers)
        .filter(|w| w.state == WorkerState::Working)
        .count();
    let ended = gs
        .iter()
        .flat_map(|g| &g.workers)
        .filter(|w| !w.state.live())
        .count();
    let message = stops.message.read().clone();
    rsx! {
        {top}
        div { class: "grid workers",
            section { class: "surface span-4",
                div { class: "row", span { class: "title", "Live workers" } }
                div { class: "num", "{live}" }
                p { class: "note",
                    "Of {started} started, under {gs.len()} "
                    if gs.len() == 1 { "supervisor." } else { "supervisors." }
                }
            }
            section { class: "surface span-4",
                div { class: "row", span { class: "title", "Holding an item" } }
                div { class: "num", "{holding}" }
                p { class: "note", "The rest of the live workers are idle." }
            }
            section { class: "surface span-4",
                div { class: "row", span { class: "title", "Ended" } }
                div { class: "num", "{ended}" }
                p { class: "note", "Finished or stopped. Their rows stay, so a pool's end is on record." }
            }
            Pools {}
            if gs.is_empty() {
                section { class: "surface span-12",
                    p { class: "note", "No supervisor has started a worker yet." }
                }
            }
            if can_stop && gs.len() > 1 && live > 0 {
                div { class: "span-12 workers-all",
                    StopAll {
                        names: live_names(&gs, None),
                        scope: "*".to_string(),
                        label: format!("Stop every live worker ({live})"),
                        stops,
                    }
                }
            }
            for g in gs.iter().cloned() {
                GroupCard { key: "{g.supervisor}", names: live_names(&gs, Some(&g.supervisor)), g, can_stop, now, stops }
            }
        }
        p { class: "note", role: "status", "data-stop-message": "", "{message}" }
        p { class: "note spend-foot",
            "A stop ends the worker at once: its token stops working and the item it holds goes back without costing a try. Releasing is the moment between the stop and that release. A worker that reported it finished shows Finished."
        }
    }
}

/// One supervisor's workers, with a stop for each live one and for the group.
#[component]
fn GroupCard(g: Group, names: Vec<String>, can_stop: bool, now: f64, stops: Stops) -> Element {
    let store: Store = use_context();
    let busy = *stops.busy.read();
    let id = format!("workers-{}", g.supervisor);
    rsx! {
        section { class: "surface span-12", "data-supervisor": "{g.supervisor}",
            div { class: "row",
                div {
                    p { class: "title", id: "{id}", "{g.supervisor}" }
                    p { class: "note", "Started {workers_noun(g.workers.len())}: {summary(&g)}" }
                }
                if can_stop && g.live > 0 {
                    StopAll { names, scope: g.supervisor.clone(), label: format!("Stop all ({})", g.live), stops }
                }
            }
            div { class: "table-wrap",
                table { class: "numbers workers-table", aria_labelledby: "{id}",
                    thead {
                        tr {
                            th { scope: "col", "Worker" }
                            th { scope: "col", "State" }
                            th { scope: "col", "Launched with" }
                            th { scope: "col", "Holding" }
                            th { scope: "col", span { class: "sr-only", "Stop" } }
                        }
                    }
                    tbody {
                        for w in g.workers.iter().cloned() {
                            tr { key: "{w.row.worker}", "data-worker": "{w.row.worker}", "data-state": w.state.key(),
                                th { scope: "row",
                                    span { class: "mono", "{w.row.worker}" }
                                    div { class: "note", "{ended(&w, now)}" }
                                }
                                td {
                                    span { class: "chip", "data-tone": state_tone(w.state), "{w.state.text()}" }
                                    if let Some(b) = beat(w.row.alive_ms, now).filter(|_| w.state.live()) {
                                        div { class: "beat note", "data-beat": if b.silent { "silent" } else { "running" }, "{b.text}" }
                                    }
                                }
                                td { class: "launch", "{launch_text(&w.row)}" }
                                td { class: "hold",
                                    match &w.hold {
                                        None => rsx! { span { class: "note", "Nothing held" } },
                                        Some(h) => {
                                            let label = h.title.as_ref().map(|t| format!("{} {t}", h.item));
                                            let quiet = h.active_ms.map(|a| format!(", last tracker write {}", since(a, now))).unwrap_or_default();
                                            rsx! {
                                                ItemLink { id: h.item.clone(), label }
                                                div { class: "note", "Attempt {h.attempt}{quiet}" }
                                            }
                                        }
                                    }
                                }
                                td {
                                    if w.state.live() && can_stop {
                                        button {
                                            class: "btn small ghost",
                                            r#type: "button",
                                            "data-stop": "{w.row.worker}",
                                            aria_label: "Stop {w.row.worker}",
                                            disabled: busy,
                                            onclick: {
                                                let name = w.row.worker.clone();
                                                move |_| stops.run(store, vec![name.clone()], name.clone())
                                            },
                                            "Stop"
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

/// A stop for many workers, asked twice: the first press says what a stop does.
#[component]
fn StopAll(names: Vec<String>, scope: String, label: String, stops: Stops) -> Element {
    let store: Store = use_context();
    let mut confirming = stops.confirming;
    let mut message = stops.message;
    let busy = *stops.busy.read();
    let noun = workers_noun(names.len());
    if confirming.read().as_deref() != Some(scope.as_str()) {
        return rsx! {
            button {
                class: "btn small ghost",
                r#type: "button",
                "data-stop-all": "{scope}",
                disabled: busy,
                onclick: move |_| {
                    confirming.set(Some(scope.clone()));
                    message.set(String::new());
                },
                "{label}"
            }
        };
    }
    rsx! {
        div { class: "stop-confirm",
            span { class: "note", "Stop {noun}? Each token stops working and what it holds goes back." }
            button {
                class: "btn small danger",
                r#type: "button",
                "data-confirm-stop": "{scope}",
                onclick: {
                    let noun = noun.clone();
                    move |_| stops.run(store, names.clone(), noun.clone())
                },
                "Stop {noun}"
            }
            button { class: "btn small ghost", r#type: "button", onclick: move |_| confirming.set(None), "Cancel" }
        }
    }
}

fn ended(w: &WorkerLine, now: f64) -> String {
    match w.row.stopped_ms {
        None => format!("started {}", since(w.row.started_ms, now)),
        Some(at) => format!(
            "{} {}",
            if w.row.finished {
                "finished"
            } else {
                "stopped"
            },
            since(at, now)
        ),
    }
}

fn state_tone(s: WorkerState) -> Option<&'static str> {
    match s {
        WorkerState::Working => Some("ok"),
        WorkerState::Releasing => Some("watch"),
        _ => None,
    }
}

fn pool_tone(t: PoolTone) -> Option<&'static str> {
    match t {
        PoolTone::Ok => Some("ok"),
        PoolTone::Warn => Some("watch"),
        PoolTone::Wait | PoolTone::Off => None,
    }
}

/// What the tracker last said about the pools.
#[derive(Clone, PartialEq)]
enum Read {
    SignedOut,
    Reading,
    Known { rows: Vec<PoolRow>, at: f64 },
    Unknown(String),
}

async fn read_pools(store: Store) -> Read {
    let Some(t) = store.tracker.peek().clone() else {
        return Read::SignedOut;
    };
    match t.pools().await {
        Ok(rows) => Read::Known {
            rows,
            at: net::now_ms(),
        },
        Err(Outcome::Refused { why, .. }) if why == "404" => Read::Unknown(
            "this tracker is older than the page; upgrade it to start agents from here.".into(),
        ),
        Err(o) => Read::Unknown(o.reason()),
    }
}

/// Each supervisor the tracker knows, its pool, and a request to start or stop it.
#[component]
fn Pools() -> Element {
    let mut store: Store = use_context();
    let mut read = use_signal(|| Read::Reading);
    let mut asking = use_signal(|| false);
    let mut said = use_signal(String::new);
    let mut typed = use_signal(BTreeMap::<String, String>::new);
    // Reads again on sign-in and sign-out, and every few seconds while the page is open.
    let signed = store.tracker.read().is_some();
    use_effect(move || {
        let _ = store.tracker.read();
        spawn(async move { read.set(read_pools(store).await) });
    });
    use_future(move || async move {
        loop {
            net::sleep(POOLS_EVERY_MS).await;
            let next = read_pools(store).await;
            if *read.peek() != next {
                read.set(next);
            }
        }
    });
    let mut ask = move |r: PoolRow, count: u32| {
        if *asking.peek() {
            return;
        }
        asking.set(true);
        said.set(if count == 0 {
            format!("Asking {} to stop its pool...", r.supervisor)
        } else {
            format!("Asking {} for {count}...", r.supervisor)
        });
        spawn(async move {
            let refused = app::request_pool(store, r.supervisor.clone(), count).await;
            asking.set(false);
            said.set(match refused {
                Some((why, reason)) => refused_text(&why).map(str::to_string).unwrap_or(reason),
                None if count == 0 => format!("Asked {} to stop.", r.supervisor),
                None => format!("Asked {} for {count}.", r.supervisor),
            });
            read.set(read_pools(store).await);
        });
    };
    let busy = *asking.read();
    let body = match &*read.read() {
        _ if !signed => rsx! {
            div { class: "workers-sign-in",
                p { class: "note", "Sign in to the tracker to start a project's agents or stop a worker." }
                button { class: "btn small", r#type: "button", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
            }
        },
        Read::SignedOut | Read::Reading => rsx! {
            p { class: "note", role: "status", "Reading the supervisors." }
        },
        Read::Unknown(why) => rsx! {
            p { class: "note", "The supervisors are not known: {why}" }
        },
        Read::Known { rows, at } => {
            let project = store.project.read().clone();
            let mine = pools_for(rows, project.as_deref());
            let at = *at;
            let none = if project.is_none() {
                "No supervisor has checked in with the tracker. Run kbl-mcp with a supervise config; it appears here within seconds."
            } else {
                "No supervisor serves this project. Run kbl-mcp with a supervise config whose [project] names its repo; it appears here within seconds."
            };
            rsx! {
                if mine.is_empty() {
                    p { class: "note", "{none}" }
                } else {
                    ul { class: "pool-list",
                        for r in mine {
                            {
                                let st = pool_status(&r, at);
                                let sup = r.supervisor.clone();
                                let field = format!("pool-count-{sup}");
                                let shown = typed.read().get(&sup).cloned().unwrap_or_else(|| {
                                    let t = r.target.unwrap_or(0.0);
                                    if t > 0.0 { format!("{t}") } else { "2".to_string() }
                                });
                                let count = request_count(&shown);
                                let running = r.live > 0.0 || r.target.unwrap_or(0.0) > 0.0;
                                let (start, stop) = (r.clone(), r.clone());
                                rsx! {
                                    li { key: "{sup}", class: "pool-line", "data-pool": "{sup}", "data-pool-state": st.tone.key(),
                                        div { class: "pool-what",
                                            p { class: "pool-name",
                                                span { class: "mono", "{sup}" }
                                                span { class: "note",
                                                    match &r.repo {
                                                        Some(repo) => rsx! { " serves {repo}" },
                                                        None => rsx! { " has no project" },
                                                    }
                                                }
                                            }
                                            p { class: "pool-status",
                                                span { class: "chip", "data-tone": pool_tone(st.tone), "data-pool-label": "", "{st.label}" }
                                                span { class: "note", "{st.detail}" }
                                            }
                                        }
                                        if r.project.is_some() {
                                            div { class: "pool-actions",
                                                label { r#for: "{field}", class: "hint", "Workers" }
                                                input {
                                                    id: "{field}",
                                                    r#type: "number",
                                                    min: "1",
                                                    max: "64",
                                                    value: "{shown}",
                                                    "data-pool-count": "{sup}",
                                                    oninput: {
                                                        let sup = sup.clone();
                                                        move |e: FormEvent| { typed.write().insert(sup.clone(), e.value()); }
                                                    },
                                                }
                                                button {
                                                    class: "btn small",
                                                    r#type: "button",
                                                    "data-pool-start": "{sup}",
                                                    disabled: busy || !count.is_some_and(|n| n > 0),
                                                    onclick: move |_| {
                                                        if let Some(n) = count.filter(|n| *n > 0) {
                                                            ask(start.clone(), n);
                                                        }
                                                    },
                                                    "Start"
                                                }
                                                if running {
                                                    button {
                                                        class: "btn small ghost",
                                                        r#type: "button",
                                                        "data-pool-stop": "{sup}",
                                                        disabled: busy,
                                                        onclick: move |_| ask(stop.clone(), 0),
                                                        "Stop pool"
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
                p { class: "note", role: "status", "data-pool-message": "", "{said}" }
            }
        }
    };
    rsx! {
        section { class: "surface span-12 pools", aria_label: "Start agents",
            div { class: "row", span { class: "title", "Start agents" } }
            {body}
            p { class: "note",
                "A request names the supervisor and a number of workers. The supervisor applies it with its own pool, on its project only, and answers. A pool starts a worker only when ready work matches."
            }
        }
    }
}
