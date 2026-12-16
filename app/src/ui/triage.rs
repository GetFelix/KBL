//! Queue triage for existing issues: the shown project's imported issues that wait for a
//! person with no agent work, what queuing does, then what was created, skipped and failed,
//! each with a link. The tracker rechecks each issue when it writes, so a decision made after
//! the preview stands. From `dashboard/src/ui/backfill-view.ts`.

use dioxus::prelude::*;

use crate::app::{self, Overlay, Store};
use crate::logic::admission::{Backfill, Waiting, backfill_line, skip_text, waiting_line};
use crate::logic::views::{View, encode_item};
use crate::net;

/// How many issues the preview and the result list by name.
const SHOWN: usize = 20;

#[derive(Clone, PartialEq)]
enum Step {
    Reading,
    Problem(String),
    Preview(Waiting),
    Done(Backfill),
}

#[component]
pub fn QueueTriage() -> Element {
    let mut store: Store = use_context();
    let mut step = use_signal(|| Step::Reading);
    let mut status = use_signal(String::new);
    let mut busy = use_signal(|| false);
    // The scope of the dialog's own component, so a queue it started finishes even if a
    // redraw replaces the part that holds the button.
    let scope = dioxus::dioxus_core::current_scope_id();
    use_hook(move || {
        spawn(async move {
            #[cfg(feature = "fixture")]
            if app::fixture_param("triage").as_deref() == Some("result") {
                step.set(Step::Done(fixture_result()));
                return;
            }
            step.set(match app::admission_preview(store).await {
                Ok(w) => Step::Preview(w),
                Err(why) => Step::Problem(why),
            });
        })
    });
    let mut close = move || store.overlay.set(Overlay::None);
    let mut queue = move |ids: Vec<String>| {
        if *busy.peek() {
            return;
        }
        busy.set(true);
        status.set(format!("Queuing triage for {}...", ids.len()));
        dioxus::dioxus_core::Runtime::current().in_scope(scope, || {
            spawn(async move {
                let r = app::admission_backfill(store, ids).await;
                busy.set(false);
                match r {
                    Ok(b) => {
                        status.set(String::new());
                        step.set(Step::Done(b));
                    }
                    Err(why) => status.set(why),
                }
            });
        });
    };
    let body = match step.read().clone() {
        Step::Reading => rsx! {
            p { class: "note", role: "status", "Reading the issues that wait..." }
        },
        Step::Problem(why) => rsx! {
            p { class: "field-error", "{why}" }
        },
        Step::Preview(w) => {
            let ids: Vec<String> = w.items.iter().map(|(i, _)| i.clone()).collect();
            let n = ids.len();
            rsx! {
                p { "data-backfill-waiting": "{w.waiting}", "{waiting_line(&w)}" }
                if !w.items.is_empty() {
                    ul { class: "triage-list",
                        for (id , title) in w.items.iter().take(SHOWN).cloned() {
                            li { key: "{id}", ItemLink { id: id.clone(), title } }
                        }
                        if w.items.len() > SHOWN {
                            li { class: "note", "and {w.items.len() - SHOWN} more" }
                        }
                    }
                }
                p { class: "note",
                    "This queues work for the issues already imported; to change what happens to issues imported from now on, change the source rule\u{2019}s mode on the Sources page."
                }
                div { class: "btns end",
                    button { class: "btn", r#type: "button", onclick: move |_| close(), "Close" }
                    button {
                        class: "btn primary",
                        r#type: "button",
                        "data-backfill-confirm": "",
                        disabled: n == 0 || *busy.read(),
                        onclick: move |_| queue(ids.clone()),
                        "Queue triage for {n}"
                    }
                }
            }
        }
        Step::Done(r) => rsx! {
            p { "data-backfill-result": "", "{backfill_line(&r)}" }
            ResultList { title: "Queued", rows: r.created.iter().map(|i| (i.clone(), String::new())).collect::<Vec<_>>() }
            ResultList { title: "Skipped", rows: r.skipped.clone() }
            ResultList { title: "Failed", rows: r.failed.clone() }
        },
    };
    let done = !matches!(*step.read(), Step::Preview(_));
    rsx! {
        div { class: "scrim", onclick: move |_| close() }
        div {
            class: "dialog surface triage",
            id: "triage",
            tabindex: "-1",
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "triage-title",
            onmounted: move |_| {
                document::eval("document.getElementById('triage')?.focus({ preventScroll: true })");
            },
            h2 { id: "triage-title", class: "title", "Queue triage for existing issues" }
            {body}
            p { class: "note", role: "status", "{status}" }
            if done {
                div { class: "btns end",
                    button { class: "btn", r#type: "button", onclick: move |_| close(), "Close" }
                }
            }
        }
    }
}

/// One of the result's lists, with why each was skipped or failed.
#[component]
fn ResultList(title: &'static str, rows: Vec<(String, String)>) -> Element {
    if rows.is_empty() {
        return rsx! {};
    }
    let more = rows.len().saturating_sub(SHOWN);
    rsx! {
        section { class: "triage-result", "data-backfill": "{title.to_lowercase()}",
            h3 { class: "triage-head", "{title}" }
            ul { class: "triage-list",
                for (id , why) in rows.into_iter().take(SHOWN) {
                    li { key: "{id}",
                        ItemLink { id: id.clone(), title: String::new() }
                        if !why.is_empty() {
                            span { class: "note", " \u{b7} {skip_text(&why)}" }
                        }
                    }
                }
                if more > 0 {
                    li { class: "note", "and {more} more" }
                }
            }
        }
    }
}

/// A link to an item that closes the dialog and opens the item, or opens it in a new tab on a
/// modified click.
#[component]
fn ItemLink(id: String, title: String) -> Element {
    let mut store: Store = use_context();
    let href = format!(
        "?{}",
        encode_item(&net::current_search(), View::All, Some(&id))
    );
    let open = id.clone();
    rsx! {
        a {
            href,
            "data-item": "{id}",
            onclick: move |e: MouseEvent| {
                let m = e.modifiers();
                if m.ctrl() || m.meta() || m.shift() {
                    return;
                }
                e.prevent_default();
                store.overlay.set(Overlay::None);
                app::open_item(store, Some(open.clone()));
            },
            span { class: "mono", "{id}" }
            if !title.is_empty() {
                " {title}"
            }
        }
    }
}

/// A result to look at in the built-in log, which sends nothing: `triage=result`.
#[cfg(feature = "fixture")]
fn fixture_result() -> Backfill {
    Backfill {
        created: vec!["gh-2260".into(), "gh-2261".into()],
        skipped: vec![("gh-2262".into(), "decided".into())],
        failed: Vec::new(),
    }
}
