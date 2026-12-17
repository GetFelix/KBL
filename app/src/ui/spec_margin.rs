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
    MarginProposal, MarginRuling, is_spec_file, margin, margin_summary, proof_text, read_cover,
    read_outline, readiness_text, section_at, shape_text, write_in,
};

use super::feature_dialogs::{self, Said};
use super::features::page_context;

const NO_HEADING: &str = "Add a heading first: a marker sits right under one.";

/// Replaces UTF-16 offsets `start..end` of the text box with `text`, as typing would, so the
/// box's own undo takes it out and its input event keeps the draft.
fn apply_edit(start: usize, end: usize, text: &str) {
    crate::dom::type_into(start, end, text);
}

fn focus_later(id: &str) {
    crate::dom::focus_still(id);
}

#[component]
pub(super) fn SpecMargin(
    feature: String,
    doc: DocRow,
    text: String,
    edit: Control,
    on_go: EventHandler<usize>,
    /// The caret's line, from 1: the section it is in leads the margin and is where Cover
    /// writes unless the person picks another.
    #[props(default = 1)]
    caret: usize,
) -> Element {
    let mut store: Store = use_context();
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
    let ready = readiness_text(&o);
    // The section Cover writes under: the person's pick, else the one the caret is in, else
    // the first. Moving the caret to another section drops the pick.
    let mut target = use_signal(String::new);
    let here = section_at(&o, caret).cloned();
    let here_slug = here.as_ref().map(|s| s.slug.clone()).unwrap_or_default();
    use_effect(use_reactive!(|here_slug| {
        let _ = &here_slug;
        if !target.peek().is_empty() {
            target.set(String::new());
        }
    }));
    let slugs: Vec<String> = o.sections.iter().map(|s| s.slug.clone()).collect();
    let picked = {
        let t = target.read();
        if slugs.contains(&t) {
            t.clone()
        } else if !here_slug.is_empty() {
            here_slug.clone()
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
        let slug = picked.clone();
        use_callback(move |n: u32| {
            if !cover_ok.enabled {
                said.set(cover_ok.reason.clone());
                return;
            }
            let slug = slug.clone();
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

    // A decision accepted with "Accept and write it here": its text goes at the end of the
    // proposal's section, or the caret's, then its number into that section's marker. Each is
    // one step of the text box's undo history.
    let written = store.written.read().clone();
    {
        let (text, o, feature, here_slug) =
            (text.clone(), o.clone(), feature.clone(), here_slug.clone());
        use_effect(use_reactive!(|written| {
            let Some(w) = written.filter(|w| w.feature == feature) else {
                return;
            };
            store.written.set(None);
            let slug = w
                .section
                .clone()
                .filter(|s| o.sections.iter().any(|x| x.slug == *s))
                .unwrap_or_else(|| here_slug.clone());
            let Some(title) = o
                .sections
                .iter()
                .find(|s| s.slug == slug)
                .map(|s| s.title.clone())
            else {
                said.set(format!(
                    "D{} is committed. Add a heading to write it under, then cover it here.",
                    w.ruling
                ));
                return;
            };
            let Some(body) = write_in(&text, &o, &slug, &w.text) else {
                return;
            };
            // The marker sits above the body, so its offsets are the same before and after.
            let cover = read_cover(&kbl_wasm::spec_cover(&text, &slug, w.ruling));
            apply_edit(body.start, body.end, &body.text);
            match cover {
                Ok(e) => {
                    apply_edit(e.start, e.end, &e.text);
                    said.set(format!(
                        "D{} is written under {title} and named in its marker. Save to open a pull request; Undo takes it out.",
                        w.ruling
                    ));
                }
                Err(why) => said.set(format!(
                    "D{} is written under {title}. Its marker could not be added: {why}",
                    w.ruling
                )),
            }
        }));
    }

    let page_c = page.clone();
    let feature_c = feature.clone();
    let write_ok = spec && edit.enabled;
    let decide = use_callback(move |(p, accept, write): (u32, bool, bool)| {
        let Some(page) = &page_c else { return };
        if write {
            store.write_here.set(Some((feature_c.clone(), p)));
        }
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
            if let Some(h) = &here {
                p { class: "note margin-caret", "At the caret: " span { dir: "auto", "{h.title}" } }
            }
            if spec {
                p { class: "note margin-ready", id: "margin-ready",
                    "data-ready": "{o.unproven.is_empty() && o.unshaped.is_empty()}",
                    "{ready}"
                }
                if let Some(shape) = shape_text(&o) {
                    p { class: "note margin-shape", id: "margin-shape", "{shape}" }
                }
                if m.top_unproven {
                    p { class: "note margin-unproven", "The text above the first heading states a requirement and names no proof." }
                }
                if m.top_unshaped {
                    p { class: "note margin-unproven", "The text above the first heading has a requirement in no EARS shape." }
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
                            class: if s.section.slug == here_slug { "margin-section margin-here" } else { "margin-section" },
                            "aria-current": (s.section.slug == here_slug).then_some("location"),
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
                            if spec && s.unproven {
                                p { class: "note margin-unproven",
                                    "States a requirement and names no proof. Add "
                                    code { "check:NAME" }
                                    " or "
                                    code { "scenario:\"NAME\"" }
                                    " or "
                                    code { "property:NAME" }
                                    " to its marker."
                                }
                            }
                            if spec && s.unshaped {
                                p { class: "note margin-unproven",
                                    "A requirement here is in no EARS shape. Write it as "
                                    code { "When …, the system SHALL …" }
                                    " or another EARS shape."
                                }
                            }
                            if spec && !s.section.proofs.is_empty() {
                                p { class: "note margin-proofs",
                                    "Proved by {s.section.proofs.iter().map(proof_text).collect::<Vec<_>>().join(\", \")}."
                                }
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
                                        ProposalLine { key: "{p.p}", p, named: None, decide, write: write_ok }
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
                                ProposalLine { key: "{p.p}", named: p.section.clone(), p, decide, write: write_ok }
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
    decide: Callback<(u32, bool, bool)>,
    /// Whether this is the spec open for editing, so an accepted decision can be written in.
    write: bool,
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
    let accept_w = accept.clone();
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
                    onclick: move |_| if accept.enabled { decide.call((n, true, false)) } else { said.set(accept.reason.clone()) },
                    "Accept"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "reject-{n}",
                    aria_label: "Reject P{n}",
                    "aria-disabled": (!reject.enabled).then_some("true"),
                    "aria-describedby": (!reject.enabled).then_some(reject_why),
                    onclick: move |_| if reject.enabled { decide.call((n, false, false)) } else { said.set(reject.reason.clone()) },
                    "Reject"
                }
                if write {
                    button {
                        class: "btn small",
                        r#type: "button",
                        id: "accept-write-{n}",
                        aria_label: "Accept P{n} and write it here",
                        "aria-disabled": (!accept_w.enabled).then_some("true"),
                        "aria-describedby": (!accept_w.enabled).then(|| format!("margin-accept-why-{n}")),
                        onclick: move |_| if accept_w.enabled { decide.call((n, true, true)) } else { said.set(accept_w.reason.clone()) },
                        "Accept and write it here"
                    }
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
