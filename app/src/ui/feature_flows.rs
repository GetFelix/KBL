//! The Artifacts tab's Flowcharts section (docs/design/spec-editor.md#flowcharts): every linked
//! flow doc with the steps ingest read and the items that change each step's file, at the status
//! the log records. It reads the page's own fold, so a step moves as soon as a record lands, and
//! every label is text. The drawn diagram is not built; the editor's preview comes with the
//! editor.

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
    let store: Store = use_context();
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
                        FlowDoc { key: "{f.a}", href: flow_href(source.as_deref(), &f), flow: f }
                    }
                }
            }
        }
    }
}

#[component]
fn FlowDoc(flow: FlowOverlay, href: Option<String>) -> Element {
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
                if f.steps.is_empty() {
                    p { class: "empty",
                        "No step is bound. A line such as %% kbl A -> docs/api.yaml#GET /orders binds step A to a file."
                    }
                } else {
                    ul { class: "plain-list flow-steps", "aria-label": "Steps of {f.path}",
                        for s in f.steps.clone() {
                            Step { key: "{s.id}", step: s }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Step(step: FlowStep) -> Element {
    let s = step;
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
