//! The editor's margin for a Markdown text (docs/design/spec-editor.md#modeler-views): each
//! section with the decisions its `kbl` marker names and their supersede chains, the current
//! decisions no section names, and, in the feature's spec file, the open proposals at the
//! section they name with the feature page's own Accept and Reject. Cover adds a decision to a
//! section's marker as a text edit in the text box, so it is one step of its undo history. The
//! margin writes nothing itself: Accept and Reject open the feature page's own dialogs.

use dioxus::prelude::*;

use crate::app::{self, FeatureDialog, Store};
use crate::logic::feature_docs::DocRow;
use crate::logic::features::{Control, PanelMode, ReasonKind};
use crate::logic::spec_marks::{
    MarginProposal, MarginRuling, is_spec_file, margin, margin_summary, read_cover, read_outline,
};

use super::feature_dialogs::{self, Said};
use super::features::page_context;

const NO_HEADING: &str = "Add a heading first: a marker sits right under one.";

/// Replaces UTF-16 offsets `start..end` of the text box with `text`, as typing would, so the
/// box's own undo takes it out and its input event keeps the draft.
fn apply_edit(start: usize, end: usize, text: &str) {
    let t = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    document::eval(&format!(
        "const b = document.getElementById('editor-text'); if (b) {{ b.focus(); b.setSelectionRange({start}, {end}); \
         if (!document.execCommand('insertText', false, {t})) {{ b.setRangeText({t}, {start}, {end}, 'end'); \
         b.dispatchEvent(new Event('input', {{ bubbles: true }})); }} }}"
    ));
}

fn focus_later(id: &str) {
    document::eval(&format!(
        "setTimeout(() => document.getElementById('{id}')?.focus({{ preventScroll: true }}), 0)"
    ));
}

#[component]
pub(super) fn SpecMargin(
    feature: String,
    doc: DocRow,
    text: String,
    edit: Control,
    on_go: EventHandler<usize>,
) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let page = app::feature_page(store, &feature);
    let ctx = match &page {
        Some(p) => page_context(store, p),
        None => Default::default(),
    };
    let t2 = text.clone();
    let outline = use_memo(use_reactive!(|t2| read_outline(&kbl_wasm::spec_outline(
        &t2
    ))));
    let o = outline.read().clone();
    let spec = is_spec_file(page.as_ref(), &doc.repo, &doc.path);
    let m = margin(&o, page.as_ref(), &ctx, spec);
    let summary = margin_summary(&m);
    // The section Cover writes under: the person's pick, or the first section.
    let mut target = use_signal(String::new);
    let slugs: Vec<String> = o.sections.iter().map(|s| s.slug.clone()).collect();
    let picked = {
        let t = target.read();
        if slugs.contains(&t) {
            t.clone()
        } else {
            slugs.first().cloned().unwrap_or_default()
        }
    };
    let picked_title = o
        .sections
        .iter()
        .find(|s| s.slug == picked)
        .map(|s| s.title.clone())
        .unwrap_or_default();
    let cover_ok = if !edit.enabled {
        edit.clone()
    } else if o.sections.is_empty() {
        Control::no(NO_HEADING)
    } else {
        edit.clone()
    };

    let cover = {
        let (text, sections, cover_ok) = (text.clone(), o.sections.clone(), cover_ok.clone());
        use_callback(move |n: u32| {
            if !cover_ok.enabled {
                said.set(cover_ok.reason.clone());
                return;
            }
            let slug = {
                let t = target.peek();
                if sections.iter().any(|s| s.slug == *t) {
                    t.clone()
                } else {
                    sections.first().map(|s| s.slug.clone()).unwrap_or_default()
                }
            };
            let Some((i, s)) = sections.iter().enumerate().find(|(_, s)| s.slug == slug) else {
                said.set("Pick a section to cover it in.".into());
                return;
            };
            match read_cover(&kbl_wasm::spec_cover(&text, &slug, n)) {
                Ok(e) => {
                    apply_edit(e.start, e.end, &e.text);
                    said.set(format!(
                        "D{n} is now named under {}. Undo takes it out.",
                        s.title
                    ));
                    // The button is gone once the decision is named: the keyboard goes to the
                    // section's line in the margin.
                    focus_later(&format!("margin-sec-{i}"));
                }
                Err(why) => said.set(why),
            }
        })
    };

    let page_c = page.clone();
    let decide = use_callback(move |(p, accept): (u32, bool)| {
        let Some(page) = &page_c else { return };
        let d = if accept {
            FeatureDialog::Panel {
                mode: PanelMode::Accept,
                ruling: None,
                proposal: Some(p),
            }
        } else {
            FeatureDialog::Reason {
                kind: ReasonKind::Reject,
                proposal: Some(p),
            }
        };
        feature_dialogs::open(store, page, d);
    });

    let n_sections = o.sections.len();
    let count = format!(
        "{n_sections} {}.",
        if n_sections == 1 {
            "section"
        } else {
            "sections"
        }
    );
    let has_page = page.is_some();

    rsx! {
        aside { class: "spec-margin", "aria-labelledby": "margin-title",
            h4 { id: "margin-title", tabindex: "-1", "Decisions in this text" }
            p { class: "sr-only", role: "status", "{summary}" }
            if n_sections == 0 {
                p { class: "note", "No headings yet. Markers sit right under a heading." }
            } else {
                p { class: "note",
                    "{count} A section names decisions with a line right under its heading, such as "
                    code { class: "marker-example", "<!-- kbl: D3 D5 -->" }
                    ". It does not show when the file is rendered."
                }
            }
            if !has_page {
                p { class: "note", "The feature page is not read yet, so the margin lists the markers alone." }
            }
            if !m.before.is_empty() {
                div { class: "margin-before",
                    h5 { "Above the first heading" }
                    ul { class: "plain-list margin-rulings",
                        for r in m.before.iter().cloned() {
                            RulingLine { key: "{r.n}", r }
                        }
                    }
                }
            }
            if !m.sections.is_empty() {
                ol { class: "plain-list margin-sections", aria_label: "Sections",
                    for (i, s) in m.sections.iter().cloned().enumerate() {
                        li {
                            key: "{s.section.slug}",
                            class: "margin-section",
                            "data-level": "{s.section.level}",
                            button {
                                class: "btn small ghost margin-goto",
                                r#type: "button",
                                id: "margin-sec-{i}",
                                aria_label: "Go to line {s.section.line}, {s.section.title}",
                                onclick: move |_| on_go.call(s.section.line),
                                span { class: "note", "Line {s.section.line}" }
                                " "
                                span { dir: "auto", "{s.section.title}" }
                            }
                            if s.rulings.is_empty() {
                                p { class: "note", "Names no decision." }
                            } else {
                                ul { class: "plain-list margin-rulings", aria_label: "Decisions {s.section.title} names",
                                    for r in s.rulings.iter().cloned() {
                                        RulingLine { key: "{r.n}", r }
                                    }
                                }
                            }
                            if !s.proposals.is_empty() {
                                ul { class: "plain-list margin-proposals", aria_label: "Proposals at {s.section.title}",
                                    for p in s.proposals.iter().cloned() {
                                        ProposalLine { key: "{p.p}", p, named: None, decide }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section { class: "margin-flagged", "aria-labelledby": "margin-flagged-title",
                h5 { id: "margin-flagged-title",
                    if m.flagged.is_empty() {
                        "Every current decision is named"
                    } else {
                        "Not named in this text ({m.flagged.len()})"
                    }
                }
                if !m.flagged.is_empty() {
                    p { class: "note",
                        "Publishing this text would not cover these. Cover one to add it to a section’s marker; the change is a step you can undo."
                    }
                    if n_sections > 0 {
                        div { class: "field",
                            label { r#for: "margin-pick", "Section to cover in" }
                            select {
                                id: "margin-pick",
                                value: "{picked}",
                                onchange: move |e| target.set(e.value()),
                                for s in o.sections.iter() {
                                    option { key: "{s.slug}", value: "{s.slug}", selected: s.slug == picked, "Line {s.line}: {s.title}" }
                                }
                            }
                        }
                    }
                    ul { class: "plain-list",
                        for r in m.flagged.iter().cloned() {
                            li { key: "{r.n}", class: "margin-ruling",
                                strong { "D{r.n}" }
                                " "
                                span { dir: "auto", "{r.title.clone().unwrap_or_default()}" }
                                " "
                                button {
                                    class: "btn small",
                                    r#type: "button",
                                    id: "margin-cover-{r.n}",
                                    aria_label: "Cover D{r.n} under {picked_title}",
                                    "aria-disabled": (!cover_ok.enabled).then_some("true"),
                                    "aria-describedby": (!cover_ok.enabled).then_some("margin-cover-why"),
                                    onclick: move |_| cover.call(r.n),
                                    "Cover D{r.n}"
                                }
                            }
                        }
                    }
                    if !cover_ok.enabled {
                        p { class: "note control-reason", id: "margin-cover-why", "{cover_ok.reason}" }
                    }
                }
            }
            if m.proposals {
                section { class: "margin-unplaced", "aria-labelledby": "margin-unplaced-title",
                    h5 { id: "margin-unplaced-title", "Not placed ({m.unplaced.len()})" }
                    if m.unplaced.is_empty() {
                        p { class: "note", "Every open proposal names a section of this text, or there is none." }
                    } else {
                        ul { class: "plain-list margin-proposals",
                            for p in m.unplaced.iter().cloned() {
                                ProposalLine { key: "{p.p}", named: p.section.clone(), p, decide }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RulingLine(r: MarginRuling) -> Element {
    rsx! {
        li { class: "margin-ruling", "data-current": "{r.current}",
            strong { "D{r.n}" }
            " "
            match (&r.title, r.current) {
                (None, _) => rsx! { span { class: "margin-flag", "unknown" } },
                (Some(t), true) => rsx! { span { dir: "auto", "{t}" } },
                (Some(t), false) => rsx! {
                    s { dir: "auto", "{t}" }
                    span { class: "margin-flag", " (replaced)" }
                },
            }
            if !r.chain.is_empty() {
                span { class: "note", " · {r.chain}" }
            }
        }
    }
}

/// An open proposal with the feature page's own Accept and Reject. A button that cannot act
/// stays and says why; Reject's reason shows only when it differs from Accept's.
#[component]
fn ProposalLine(
    p: MarginProposal,
    named: Option<String>,
    decide: Callback<(u32, bool)>,
) -> Element {
    let Said(mut said) = use_context();
    let n = p.p;
    let reject_own = !p.reject.enabled && p.reject.reason != p.accept.reason;
    let reject_why = if reject_own {
        format!("margin-reject-why-{n}")
    } else {
        format!("margin-accept-why-{n}")
    };
    let (accept, reject) = (p.accept.clone(), p.reject.clone());
    rsx! {
        li { class: "margin-proposal", "data-proposal": "{n}",
            p { strong { "P{n}" } " " span { dir: "auto", "{p.title}" } }
            p { class: "note",
                "{p.source}"
                if let Some(s) = &named {
                    " · names section “{s}”, which this text does not have"
                }
            }
            if !p.flag.is_empty() {
                p { class: "source-flag note", "{p.flag}" }
            }
            div { class: "btns",
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "accept-{n}",
                    aria_label: "Accept P{n}",
                    "aria-disabled": (!accept.enabled).then_some("true"),
                    "aria-describedby": (!accept.enabled).then(|| format!("margin-accept-why-{n}")),
                    onclick: move |_| if accept.enabled { decide.call((n, true)) } else { said.set(accept.reason.clone()) },
                    "Accept"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "reject-{n}",
                    aria_label: "Reject P{n}",
                    "aria-disabled": (!reject.enabled).then_some("true"),
                    "aria-describedby": (!reject.enabled).then_some(reject_why),
                    onclick: move |_| if reject.enabled { decide.call((n, false)) } else { said.set(reject.reason.clone()) },
                    "Reject"
                }
            }
            if !p.accept.enabled {
                p { class: "note control-reason", id: "margin-accept-why-{n}", "{p.accept.reason}" }
            }
            if reject_own {
                p { class: "note control-reason", id: "margin-reject-why-{n}", "{p.reject.reason}" }
            }
        }
    }
}
