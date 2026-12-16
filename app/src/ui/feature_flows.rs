//! The Artifacts tab's Flowcharts section (docs/design/spec-editor.md#flowcharts): every linked
//! flow doc with the steps ingest read and the items that change each step's file, at the status
//! the log records. It reads the page's own fold, so a step moves as soon as a record lands, and
//! every label is text. The drawn diagram is not built. A step whose file is linked opens it in
//! the editor, and the editor's preview lists a text's steps with the same rows.

use dioxus::prelude::*;

use crate::app::{self, Store};
use crate::logic::flow::{
    FlowOverlay, FlowStep, NOT_DRAWN_LINE, binding_text, flow_href, item_status, items_text,
    read_text, step_words,
};
use crate::logic::plural;

use super::panel::ItemLink;

#[component]
pub(super) fn Flows(feature: String) -> Element {
    let mut store: Store = use_context();
    let f2 = feature.clone();
    let open = use_callback(move |a: u32| store.editing.set(Some((f2.clone(), a))));
    let page = app::feature_page(store, &feature);
    let source = page.as_ref().and_then(|p| p.source.clone());
    let flows = page.map(|p| p.flows).unwrap_or_default();
    rsx! {
        section { class: "docs-sec docs-flows", "aria-labelledby": "docs-flows-title",
            h4 { id: "docs-flows-title", tabindex: "-1",
                "Flowcharts "
                span { class: "note", "({flows.len()})" }
            }
            p { class: "note flow-not-drawn", "{NOT_DRAWN_LINE}" }
            p { class: "note",
                "Each step a %% kbl line binds shows the items that change its file, at the status the log records."
            }
            if flows.is_empty() {
                p { class: "empty", "No flowchart is linked yet. Link a .mmd file to see its steps here." }
            } else {
                ul { class: "plain-list flow-docs",
                    for f in flows {
                        FlowDoc { key: "{f.a}", href: flow_href(source.as_deref(), &f), flow: f, open }
                    }
                }
            }
        }
    }
}

#[component]
fn FlowDoc(flow: FlowOverlay, href: Option<String>, open: EventHandler<u32>) -> Element {
    let f = flow;
    let failed = f.error.is_some();
    rsx! {
        li { class: "flow-doc", "data-flow": "{f.a}",
            div { class: "doc-head",
                strong { "{f.title}" }
                code { "{f.path}" }
                span { class: "note", "{f.repo}" }
                if let Some(h) = href {
                    a {
                        class: "flow-github",
                        href: "{h}",
                        target: "_blank",
                        rel: "noopener noreferrer",
                        aria_label: "Open {f.path} on GitHub",
                        "Open on GitHub"
                    }
                }
            }
            p { class: if failed { "doc-state doc-failing" } else { "doc-state note" }, "{read_text(&f)}" }
            if f.commit.is_some() {
                StepList { steps: f.steps.clone(), label: "Steps of {f.path}", open: Some(open) }
            }
        }
    }
}

/// The steps of one flow, or what to do when it binds none. `open` is None before the page's
/// fold knows the doc: each step shows its binding alone.
#[component]
pub(super) fn StepList(
    steps: Vec<FlowStep>,
    label: String,
    open: Option<EventHandler<u32>>,
) -> Element {
    if steps.is_empty() {
        return rsx! {
            p { class: "empty",
                "No step is bound. A line such as %% kbl A -> docs/api.yaml#GET /orders binds step A to a file."
            }
        };
    }
    rsx! {
        ul { class: "plain-list flow-steps", "aria-label": "{label}",
            for s in steps {
                Step { key: "{s.id}", step: s, open }
            }
        }
    }
}

#[component]
fn Step(step: FlowStep, open: Option<EventHandler<u32>>) -> Element {
    let s = step;
    if open.is_none() {
        return rsx! {
            li { class: "flow-step", "data-step": "{s.id}",
                div { class: "flow-step-head",
                    strong { class: "flow-step-id", "{s.id}" }
                    span { class: "note", "binds" }
                    code { "{binding_text(&s)}" }
                }
            }
        };
    }
    let (glyph, label) = step_words(&s);
    let target = binding_text(&s);
    let note = if s.a.is_none() {
        format!(
            "{} is not linked to this feature, so no item shows here. Link it to see the items that change it.",
            s.doc
        )
    } else {
        items_text(&s.items)
    };
    rsx! {
        li { class: "flow-step s-{s.status.key()}", "data-step": "{s.id}",
            div { class: "flow-step-head",
                span { class: "flow-status",
                    span { "aria-hidden": "true", "{glyph}" }
                    " {label}"
                }
                strong { class: "flow-step-id", "{s.id}" }
                span { class: "note", "binds" }
                code { "{target}" }
                if let (Some(a), Some(open)) = (s.a, open) {
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "flow-open-{super::feature_docs::dom_id(&s.id)}-{a}",
                        aria_label: "Open {s.doc} in the editor",
                        onclick: move |_| open.call(a),
                        "Open"
                    }
                }
            }
            p { class: "note flow-step-note", "{note}" }
            if !s.items.is_empty() {
                ul {
                    class: "plain-list flow-items",
                    "aria-label": "{plural(s.items.len(), \"item\", \"items\")} that change {s.doc}",
                    for i in s.items.clone() {
                        {
                            let st = item_status(&i);
                            rsx! {
                                li { key: "{i.item}", class: "flow-item s-{st.key()}",
                                    span { class: "flow-item-status",
                                        span { "aria-hidden": "true", "{st.glyph()}" }
                                        " {st.label()}"
                                    }
                                    ItemLink { id: i.item.clone() }
                                    span { "{i.title}" }
                                    if let Some(sec) = &i.section {
                                        span { class: "note", "in {sec}" }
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
