//! The Artifacts tab of a feature: the files it links grouped by kind, how they relate, which
//! items change or read them, the dependencies that follow, and what analysis agents propose.
//! Everything comes from the tracker's docs read (logic/feature_docs.rs), so what shows is what
//! the log holds; a button that cannot act stays in the page and says who can. The routes
//! decide again on every write.

use dioxus::prelude::*;

use crate::app::{self, Auth, EditKind, FeatureDialog, Store};
use crate::logic::feature_docs::{
    DocKind, DocRole, DocRow, DocsContext, DocsPage, EdgeAct, EdgeKind, KIND_ORDER, LIMIT_SECTION,
    LIMIT_TITLE, LIMIT_WHY, LINK_REJECT_MAX, LinkRow, LinkState, RELS, RelKind, analysis_control,
    analysis_request, doc_controls, doc_name, doc_state, docs_summary, edge_request, group_docs,
    item_doc_remove_request, item_doc_request, kind_for, link_accept_request, link_controls,
    link_queue, link_reject_problem, link_reject_request, link_request, link_state_text, link_text,
    links_stamp, path_problem, rel_remove_request, rel_request, rel_text, repo_problem, save_state,
    title_problem, unlink_request,
};
use crate::logic::features::{Control, Request};
use crate::logic::spec_marks::is_spec_file;
use crate::net;

use super::feature_dialogs::{Said, typing};
use super::panel::ItemLink;

/// An id fit for an element: letters, digits and hyphens.
pub(super) fn dom_id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The tab: signed out, reading, a refusal, or the page. With `spec`, the Spec tab: the same
/// read, with the feature's spec file open in the editor.
#[component]
pub(super) fn ArtifactsTab(id: String, #[props(default)] spec: bool) -> Element {
    let mut store: Store = use_context();
    let person = match &*store.auth.read() {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    // The page's own fold sees a new proposal first: a new stamp reads the tracker again.
    let stamp = app::feature_page(store, &id)
        .map(|p| links_stamp(&p.links))
        .unwrap_or_default();
    let want = (person.clone(), id.clone(), stamp);
    use_effect(use_reactive!(|want| {
        if let (Some(p), id, stamp) = want {
            app::read_docs(store, format!("{p}|{id}"), id, stamp);
        }
    }));
    let read = store.docs_read.read().clone();
    let here = person
        .as_ref()
        .is_some_and(|p| read.key == format!("{p}|{id}"));
    let gone = here
        && store.editing.read().as_ref().is_some_and(|(f, a)| {
            *f == id
                && read
                    .page
                    .as_ref()
                    .is_some_and(|p| !p.docs.iter().any(|d| d.a == *a))
        });
    use_effect(use_reactive!(|gone| {
        if gone {
            store.editing.set(None);
            if let Some(Said(mut s)) = try_consume_context::<Said>() {
                s.set("This artifact was unlinked, so the editor closed. Your draft stays in this browser.".into());
            }
        }
    }));
    // `doc=A` opens the editor on the built-in log's artifact A, for screenshots.
    #[cfg(feature = "fixture")]
    {
        let id = id.clone();
        use_hook(move || {
            if spec {
                return;
            }
            if let Some(a) = app::fixture_param("doc").and_then(|a| a.parse::<u32>().ok()) {
                store.editing.set(Some((id, a)));
            }
        });
    }
    // GitHub sends the browser back with the save's result on the address: said once, then
    // taken off so a reload does not say it again.
    let mut back = use_signal(|| None::<(String, bool)>);
    use_hook(move || {
        if let Some((msg, failed, rest)) =
            crate::logic::doc_editor::take_save_result(&net::opened_with())
        {
            back.set(Some((msg, failed)));
            net::set_address(&rest, false);
        }
    });
    let body = if person.is_none() {
        rsx! {
            p { class: "note", "Sign in to the tracker to see this feature's artifacts. Sign in to act." }
            div { class: "btns",
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| store.sign_in_open.set(true),
                    "Sign in"
                }
            }
        }
    } else if let Some(page) = read.page.clone().filter(|_| here)
        && spec
    {
        let fp = app::feature_page(store, &id);
        let found = page
            .docs
            .iter()
            .find(|d| is_spec_file(fp.as_ref(), &d.repo, &d.path))
            .cloned();
        match found {
            Some(doc) => rsx! {
                {rsx! { super::doc_editor::Editor { key: "spec-{id}-{doc.a}", feature: id.clone(), doc, page, checking: read.checking, spec_tab: true } }}
            },
            None => rsx! {
                NoSpecDoc { id: id.clone(), page, checking: read.checking }
            },
        }
    } else if let Some(page) = read.page.clone().filter(|_| here) {
        let editing = store.editing.read().clone().filter(|(f, _)| *f == id);
        match editing.and_then(|(_, a)| page.docs.iter().find(|d| d.a == a).cloned()) {
            Some(doc) => rsx! {
                {rsx! { super::doc_editor::Editor { key: "{id}-{doc.a}", feature: id.clone(), doc, page, checking: read.checking } }}
            },
            None => rsx! {
                Page { id: id.clone(), page, checking: read.checking }
            },
        }
    } else if let Some(why) = read.problem.clone().filter(|_| here) {
        rsx! {
            p { class: "field-error", role: "alert", "{why}" }
        }
    } else {
        rsx! {
            p { class: "note", role: "status", "Reading the artifacts." }
        }
    };
    rsx! {
        section { class: if spec { "surface docs spec-tab" } else { "surface docs" }, "aria-labelledby": "docs-title",
            h3 { id: "docs-title", tabindex: "-1", if spec { "Spec" } else { "Artifacts" } }
            p { class: "note",
                if spec {
                    "The feature's spec, opened at the text ingest last read. The decisions each section names and the open proposals sit beside it, following the line you are on."
                } else {
                    "The files this feature is built from. Ingest reads each one from its repo's default branch and the tracker keeps a short summary, never the file itself."
                }
            }
            if let Some((msg, failed)) = back() {
                p { class: if failed { "field-error" } else { "note" }, role: if failed { "alert" } else { "status" }, "{msg}" }
            }
            {body}
        }
    }
}

/// The Spec tab when the spec is not an artifact yet: link the spec file first, or link the
/// linked spec file as an artifact so the editor can open it.
#[component]
fn NoSpecDoc(id: String, page: DocsPage, checking: bool) -> Element {
    let mut store: Store = use_context();
    let c = DocsContext {
        signed_in: true,
        checking,
        page: Some(&page),
    };
    let (link, _) = doc_controls(c);
    match app::feature_page(store, &id).and_then(|p| p.spec) {
        None => rsx! {
            p { class: "note", "This feature has no spec file yet. Link one, and it opens here." }
            div { class: "btns",
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "feature-link-spec",
                    onclick: move |_| store.feature_dialog.set(FeatureDialog::Edit(EditKind::LinkSpec)),
                    "Link spec\u{2026}"
                }
            }
        },
        Some(s) => {
            let title = s.path.rsplit('/').next().unwrap_or(&s.path).to_string();
            rsx! {
                p { class: "note",
                    "The spec is "
                    code { "{s.path}" }
                    " in {s.repo}, but it is not linked as an artifact, so ingest does not read its text for the editor. Link it, and it opens here once ingest has read it."
                }
                div { class: "btns",
                    Act {
                        label: "Link the spec as an artifact",
                        aria: "Link {s.path} as an artifact",
                        control: link,
                        req: link_request(&id, DocKind::Spec, &s.repo, &s.path, &title),
                        done: "Spec linked as an artifact.",
                        focus: "spec-link-doc",
                    }
                }
            }
        }
    }
}

#[component]
fn Page(id: String, page: DocsPage, checking: bool) -> Element {
    let c = DocsContext {
        signed_in: true,
        checking,
        page: Some(&page),
    };
    let (link, wire) = doc_controls(c);
    let groups = group_docs(&page.docs);
    let ask = analysis_control(c);
    let queue = link_queue(&page.proposals);
    let open = queue.iter().filter(|l| l.state == LinkState::Open).count();
    let links: Vec<(LinkRow, Control, Control, String)> = queue
        .into_iter()
        .map(|l| {
            let (a, r) = link_controls(c, &l);
            let what = link_text(&page.docs, &l.link);
            (l, a, r, what)
        })
        .collect();
    let docs = page.docs.clone();
    let feature = id.clone();
    rsx! {
        p { class: "note docs-summary", role: "status", "{docs_summary(&page)}" }
        if groups.is_empty() {
            p { class: "empty", "No artifacts are linked yet. Link a spec, a design, an API or a data model below." }
        } else {
            div { class: "docs-groups",
                for (kind, rows) in groups {
                    section { class: "doc-group", key: "{kind.key()}", "aria-label": kind.label(),
                        h4 { class: "doc-group-title",
                            "{kind.label()} "
                            span { class: "note", "({rows.len()})" }
                        }
                        ul { class: "plain-list doc-rows",
                            for d in rows {
                                DocItem { key: "{d.a}", feature: feature.clone(), doc: d, control: link.clone() }
                            }
                        }
                    }
                }
            }
        }
        if !page.unlinked_refs.is_empty() {
            section { class: "docs-sec docs-unlinked", "aria-label": "References to files that are not linked",
                h4 { "Mentioned but not linked" }
                p { class: "note", "These files are named inside a linked artifact. Link one to see how it relates." }
                ul { class: "plain-list",
                    for u in page.unlinked_refs.clone() {
                        li { key: "{u.doc}-{u.path}",
                            code { "{u.path}" }
                            " "
                            span { class: "note", "in {doc_name(&docs, u.doc)}" }
                        }
                    }
                }
            }
        }
        super::feature_flows::Flows { feature: id.clone() }
        section { class: "docs-sec docs-links", "aria-labelledby": "docs-links-title",
            h4 { id: "docs-links-title", tabindex: "-1",
                "Proposed links "
                span { class: "note", "({open} open)" }
            }
            if let Some(a) = &page.analysis {
                p { class: "note",
                    "An agent maps the artifacts on "
                    ItemLink { id: a.clone() }
                    ". What it proposes links nothing until someone accepts it."
                }
            } else {
                p { class: "note", "An agent proposes how artifacts and items relate. Nothing is linked until someone accepts it." }
                div { class: "btns",
                    Act {
                        label: "Ask an agent to map the artifacts",
                        aria: "Ask an agent to map the artifacts",
                        control: ask,
                        req: analysis_request(&id),
                        done: "An agent is asked to map the artifacts.",
                        focus: "analysis-request",
                    }
                }
            }
            if links.is_empty() {
                p { class: "empty", "No proposals yet." }
            } else {
                ul { class: "plain-list link-rows",
                    for (l, accept, reject, what) in links {
                        LinkItem { key: "{l.q}", feature: id.clone(), docs: docs.clone(), link: l, accept, reject, what }
                    }
                }
            }
        }
        Relations { feature: id.clone(), page: page.clone(), wire: wire.clone() }
        ItemLinks { feature: id.clone(), page: page.clone(), wire: wire.clone() }
        {rsx! { super::feature_code::CodeSection { key: "{id}", feature: id.clone(), page: page.clone() } }}
        Edges { feature: id.clone(), page: page.clone(), wire: wire.clone() }
        div { class: "docs-forms",
            LinkForm { feature: id.clone(), control: link }
            RelForm { feature: id.clone(), page: page.clone(), control: wire.clone() }
            ItemForm { feature: id.clone(), page: page.clone(), control: wire.clone() }
            EdgeForm { feature: id.clone(), page, control: wire }
        }
    }
}

/// One write behind a button that stays in the page when it cannot act, with the reason under
/// it. Once the tracker takes it the page says `done` and reads the artifacts again.
#[component]
pub(super) fn Act(
    label: String,
    aria: String,
    control: Control,
    req: Request,
    done: String,
    focus: String,
) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let mut err = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let id = format!("act-{}", dom_id(&focus));
    let reason_id = format!("{id}-why");
    let enabled = control.enabled;
    let off = !enabled || busy();
    rsx! {
        span { class: "mini",
            button {
                class: "btn small",
                r#type: "button",
                id: "{id}",
                aria_label: "{aria}",
                "aria-disabled": off.then_some("true"),
                "aria-describedby": (!enabled).then(|| reason_id.clone()),
                onclick: move |_| {
                    if !enabled {
                        said.set(control.reason.clone());
                        return;
                    }
                    if busy() {
                        return;
                    }
                    busy.set(true);
                    err.set(String::new());
                    let req = req.clone();
                    let done = done.clone();
                    spawn(async move {
                        match app::feature_write(store, req).await {
                            Ok(()) => {
                                said.set(done);
                                app::reread_docs(store);
                            }
                            Err(why) => err.set(why),
                        }
                        busy.set(false);
                    });
                },
                "{label}"
            }
            if !enabled {
                span { class: "note control-reason", id: "{reason_id}", "{control.reason}" }
            }
            if !err.read().is_empty() {
                span { class: "field-error", role: "alert", "{err}" }
            }
        }
    }
}

#[component]
fn DocItem(feature: String, doc: DocRow, control: Control) -> Element {
    let mut store: Store = use_context();
    let feature2 = feature.clone();
    let a = doc.a;
    let saved = save_state(&doc);
    let failed_save = doc
        .save
        .as_ref()
        .is_some_and(|s| s.state == crate::logic::feature_docs::SaveState::Failed);
    let pr = doc.pr.as_ref().map(|p| p.pr.clone());
    let state_class = if doc.failing {
        "doc-state doc-failing"
    } else {
        "note doc-state"
    };
    rsx! {
        li { class: "doc-row", "data-doc": "{doc.a}",
            div { class: "doc-head",
                strong { "{doc.title}" }
                " "
                code { class: "mono", "{doc.path}" }
                " "
                span { class: "note", "{doc.repo}" }
            }
            p { class: "{state_class}", "{doc_state(&doc)}" }
            if !saved.is_empty() || pr.is_some() {
                p { class: if failed_save { "doc-save doc-failing" } else { "note doc-save" },
                    "{saved}"
                    if let Some(pr) = pr {
                        " "
                        a {
                            href: "{pr}",
                            rel: "noopener noreferrer",
                            target: "_blank",
                            aria_label: "Open the pull request for {doc.path}",
                            "Open the pull request"
                        }
                    }
                }
            }
            div { class: "btns doc-actions",
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "open-doc-{doc.a}",
                    aria_label: "Open {doc.path} in the editor",
                    onclick: move |_| store.editing.set(Some((feature2.clone(), a))),
                    "Open"
                }
                Act {
                    label: "Unlink",
                    aria: "Unlink {doc.path}",
                    control,
                    req: unlink_request(&feature, doc.a),
                    done: "Artifact unlinked.",
                    focus: "unlink-{doc.a}",
                }
            }
        }
    }
}

/// One proposal: what it adds, the agent's reason as text, who proposed it, and Accept and
/// Reject or how it ended. Reject asks for its reason in place.
#[component]
fn LinkItem(
    feature: String,
    docs: Vec<DocRow>,
    link: LinkRow,
    accept: Control,
    reject: Control,
    what: String,
) -> Element {
    let Said(mut said) = use_context();
    let mut rejecting = use_signal(|| false);
    let cited: Vec<String> = link.docs.iter().map(|a| doc_name(&docs, *a)).collect();
    let q = link.q;
    let state = link.state.key();
    rsx! {
        li { class: "link-row", "data-link": "{q}", "data-state": state,
            div { class: "link-head",
                span { class: "note link-q", "L{q}" }
                " "
                strong { "{what}" }
            }
            p { class: "link-reason",
                span { class: "note", "{link.by} on {link.item}: " }
                "{link.reason}"
                if !cited.is_empty() {
                    span { class: "note", " Cites {cited.join(\", \")}." }
                }
            }
            if link.state != LinkState::Open {
                p { class: "note", "{link_state_text(&link.state)}" }
            } else {
                div { class: "btns link-actions",
                    Act {
                        label: "Accept",
                        aria: "Accept L{q}: {what}",
                        control: accept,
                        req: link_accept_request(&feature, q),
                        done: "Accepted: {what}.",
                        focus: "link-accept-{q}",
                    }
                    span { class: "mini",
                        button {
                            class: "btn small",
                            r#type: "button",
                            id: "act-link-reject-{q}",
                            aria_label: "Reject L{q}: {what}",
                            "aria-disabled": (!reject.enabled).then_some("true"),
                            "aria-expanded": if rejecting() { "true" } else { "false" },
                            onclick: move |_| {
                                if !reject.enabled {
                                    said.set(reject.reason.clone());
                                    return;
                                }
                                rejecting.set(true);
                                crate::dom::focus(&format!("link-reason-{q}"));
                            },
                            "Reject"
                        }
                    }
                }
                if rejecting() {
                    RejectForm { feature: feature.clone(), q, what: what.clone(), open: rejecting }
                }
            }
        }
    }
}

#[component]
fn RejectForm(feature: String, q: u32, what: String, open: Signal<bool>) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let mut reason = use_signal(String::new);
    let mut err = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut open = open;
    let back = move || {
        open.set(false);
        crate::dom::focus(&format!("act-link-reject-{q}"));
    };
    let mut back_esc = back;
    let mut back_btn = back;
    rsx! {
        form {
            class: "link-reject",
            "aria-label": "Reject L{q}",
            novalidate: true,
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Escape {
                    e.stop_propagation();
                    back_esc();
                }
            },
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                let text = reason.read().clone();
                let msg = link_reject_problem(&text);
                err.set(msg.clone());
                if !msg.is_empty() || busy() {
                    return;
                }
                busy.set(true);
                let req = link_reject_request(&feature, q, &text);
                let done = format!("Rejected: {what}.");
                spawn(async move {
                    match app::feature_write(store, req).await {
                        Ok(()) => {
                            said.set(done);
                            open.set(false);
                            app::reread_docs(store);
                        }
                        Err(why) => err.set(why),
                    }
                    busy.set(false);
                });
            },
            div { class: "field",
                label { class: "field-label", r#for: "link-reason-{q}", "Why reject it" }
                input {
                    id: "link-reason-{q}",
                    r#type: "text",
                    autocomplete: "off",
                    maxlength: "{LINK_REJECT_MAX}",
                    "aria-describedby": "link-reason-{q}-hint",
                    value: "{reason}",
                    onfocus: move |_| typing(store, true),
                    onblur: move |_| typing(store, false),
                    oninput: move |e| reason.set(e.value()),
                }
                p { class: "hint field-hint", id: "link-reason-{q}-hint", "The agent and the next person read this." }
            }
            p { class: "field-error", role: "alert", "{err}" }
            div { class: "btns",
                button { class: "btn small", r#type: "submit", "aria-disabled": busy().then_some("true"), "Reject proposal" }
                button { class: "btn small ghost", r#type: "button", onclick: move |_| back_btn(), "Cancel" }
            }
        }
    }
}

#[component]
fn Relations(feature: String, page: DocsPage, wire: Control) -> Element {
    let docs = page.docs.clone();
    let empty = page.rels.is_empty() && page.derived_rels.is_empty();
    rsx! {
        section { class: "docs-sec docs-rels", "aria-label": "Relations",
            h4 { "How artifacts relate" }
            if empty {
                p { class: "empty", "No relations yet. Ingest adds the ones it can read from the files." }
            } else {
                ul { class: "plain-list",
                    for r in page.rels.clone() {
                        li { class: "rel-row", key: "l{r.l}",
                            "{rel_text(&docs, r.from, r.to, r.rel)} "
                            span { class: "note", "by hand" }
                            " "
                            Act {
                                label: "Remove",
                                aria: "Remove: {rel_text(&docs, r.from, r.to, r.rel)}",
                                control: wire.clone(),
                                req: rel_remove_request(&feature, r.l),
                                done: "Relation removed.",
                                focus: "rel-{r.l}",
                            }
                        }
                    }
                    for (i, r) in page.derived_rels.clone().into_iter().enumerate() {
                        li { class: "rel-row", key: "d{i}",
                            "{rel_text(&docs, r.from, r.to, r.rel)} "
                            span { class: "note", "read from the file" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ItemLinks(feature: String, page: DocsPage, wire: Control) -> Element {
    let docs = page.docs.clone();
    rsx! {
        section { class: "docs-sec docs-items", "aria-label": "Items and artifacts",
            h4 { "Items and the artifacts they touch" }
            if page.item_links.is_empty() {
                p { class: "empty", "No item is linked to an artifact yet." }
            } else {
                ul { class: "plain-list",
                    for l in page.item_links.clone() {
                        li { class: "item-link-row", key: "{l.item}-{l.a}",
                            ItemLink { id: l.item.clone() }
                            " {l.role.key()} "
                            code { class: "mono", "{doc_name(&docs, l.a)}" }
                            if let Some(s) = l.section.clone().filter(|s| !s.is_empty()) {
                                " in "
                                em { "{s}" }
                            }
                            " "
                            Act {
                                label: "Remove",
                                aria: "Remove: {l.item} {l.role.key()} {doc_name(&docs, l.a)}",
                                control: wire.clone(),
                                req: item_doc_remove_request(&feature, &l.item, l.a),
                                done: "Item unlinked.",
                                focus: "itemdoc-{l.item}-{l.a}",
                            }
                        }
                    }
                }
            }
            if !page.overlaps.is_empty() {
                ul { class: "plain-list docs-overlaps",
                    for o in page.overlaps.clone() {
                        li { key: "{o.doc}-{o.a}-{o.b}",
                            "{o.a} and {o.b} both change {doc_name(&docs, o.doc)}."
                        }
                    }
                }
            }
        }
    }
}

/// How an edge came to be: by hand with its reason, or read from the artifacts.
fn edge_note(e: &crate::logic::feature_docs::EdgeRow) -> String {
    match (e.kind, &e.why) {
        (EdgeKind::Hard, Some(w)) if !w.is_empty() => format!("by hand: {w}"),
        (EdgeKind::Hard, _) => "by hand".into(),
        _ => e
            .reason
            .clone()
            .unwrap_or_else(|| "read from the artifacts".into()),
    }
}

#[component]
fn Edges(feature: String, page: DocsPage, wire: Control) -> Element {
    rsx! {
        section { class: "docs-sec docs-edges", "aria-label": "Dependencies",
            h4 { "Dependencies" }
            if page.edges.is_empty() {
                p { class: "empty", "No dependencies yet." }
            } else {
                ul { class: "plain-list",
                    for e in page.edges.clone() {
                        li {
                            class: "edge-row",
                            key: "{e.item}-{e.on}",
                            "data-kind": if e.kind == EdgeKind::Hard { "hard" } else { "derived" },
                            ItemLink { id: e.item.clone() }
                            " waits for "
                            ItemLink { id: e.on.clone() }
                            " "
                            span { class: "note", "{edge_note(&e)}" }
                            " "
                            if e.kind == EdgeKind::Hard {
                                Act {
                                    label: "Remove",
                                    aria: "Remove: {e.item} waits for {e.on}",
                                    control: wire.clone(),
                                    req: edge_request(&feature, EdgeAct::Remove, &e.item, &e.on, ""),
                                    done: "Dependency removed.",
                                    focus: "edge-{e.item}-{e.on}",
                                }
                            } else {
                                Act {
                                    label: "Dismiss",
                                    aria: "Dismiss: {e.item} waits for {e.on}",
                                    control: wire.clone(),
                                    req: edge_request(&feature, EdgeAct::Dismiss, &e.item, &e.on, ""),
                                    done: "Dependency dismissed.",
                                    focus: "edge-{e.item}-{e.on}",
                                }
                            }
                        }
                    }
                }
            }
            if !page.not_applied.is_empty() {
                ul { class: "plain-list",
                    for n in page.not_applied.clone() {
                        li { class: "note", key: "{n.item}-{n.on}",
                            {
                                let why = if n.cycle { "it would make a loop".to_string() } else { n.reason.clone() };
                                format!("Not applied: {} waits for {} ({why}).", n.item, n.on)
                            }
                        }
                    }
                }
            }
            if !page.dismissed.is_empty() {
                h5 { class: "docs-sub", "Dismissed" }
                ul { class: "plain-list",
                    for d in page.dismissed.clone() {
                        li { class: "edge-row", key: "{d.item}-{d.on}",
                            ItemLink { id: d.item.clone() }
                            " no longer waits for "
                            ItemLink { id: d.on.clone() }
                            " "
                            Act {
                                label: "Restore",
                                aria: "Restore: {d.item} waits for {d.on}",
                                control: wire.clone(),
                                req: edge_request(&feature, EdgeAct::Restore, &d.item, &d.on, ""),
                                done: "Dependency restored.",
                                focus: "restore-{d.item}-{d.on}",
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A form's submit: off when it cannot act, with the reason under it, and the error line.
#[component]
pub(super) fn Submit(
    id: String,
    label: String,
    control: Control,
    busy: bool,
    err: String,
) -> Element {
    let reason_id = format!("{id}-why");
    rsx! {
        p { class: "field-error", role: "alert", "{err}" }
        div { class: "btns",
            button {
                class: "btn small",
                r#type: "submit",
                "aria-disabled": (!control.enabled || busy).then_some("true"),
                "aria-describedby": (!control.enabled).then(|| reason_id.clone()),
                "{label}"
            }
        }
        if !control.enabled {
            p { class: "note control-reason", id: "{reason_id}", "{control.reason}" }
        }
    }
}

/// A labelled input or select. `hint` is optional.
#[component]
pub(super) fn Labelled(
    id: String,
    label: String,
    hint: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "field",
            label { class: "field-label", r#for: "{id}", "{label}" }
            {children}
            if let Some(h) = hint {
                p { class: "hint field-hint", id: "{id}-hint", "{h}" }
            }
        }
    }
}

/// Sends a form's write: says the refusal in `err`, or `done` and reads the page again.
pub(super) fn send(
    store: Store,
    mut said: Signal<String>,
    mut err: Signal<String>,
    mut busy: Signal<bool>,
    req: Request,
    done: &'static str,
    after: impl FnOnce() + 'static,
) {
    if busy() {
        return;
    }
    busy.set(true);
    err.set(String::new());
    spawn(async move {
        match app::feature_write(store, req).await {
            Ok(()) => {
                said.set(done.into());
                after();
                app::reread_docs(store);
            }
            Err(why) => err.set(why),
        }
        busy.set(false);
    });
}

pub(super) fn focus(id: &'static str) {
    spawn(async move {
        crate::dom::focus(id);
    });
}

#[component]
pub(super) fn TextInput(
    id: String,
    value: Signal<String>,
    placeholder: Option<String>,
    max: Option<usize>,
    hinted: Option<bool>,
) -> Element {
    let store: Store = use_context();
    let mut value = value;
    rsx! {
        input {
            id: "{id}",
            r#type: "text",
            autocomplete: "off",
            spellcheck: "false",
            placeholder,
            maxlength: max.map(|m| m.to_string()),
            "aria-describedby": (hinted == Some(true)).then(|| format!("{id}-hint")),
            value: "{value}",
            onfocus: move |_| typing(store, true),
            onblur: move |_| typing(store, false),
            oninput: move |e| value.set(e.value()),
        }
    }
}

#[component]
pub(super) fn Pick(id: String, value: Signal<String>, options: Vec<(String, String)>) -> Element {
    let mut value = value;
    rsx! {
        select {
            id: "{id}",
            class: "field-select",
            value: "{value}",
            onchange: move |e| value.set(e.value()),
            for (v, l) in options {
                option { key: "{v}", value: "{v}", selected: *value.read() == v, "{l}" }
            }
        }
    }
}

#[component]
fn LinkForm(feature: String, control: Control) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let mut kind = use_signal(|| "spec".to_string());
    let mut repo = use_signal(String::new);
    let path = use_signal(String::new);
    let mut name = use_signal(String::new);
    let err = use_signal(String::new);
    let busy = use_signal(|| false);
    // The path suggests the kind, until the person picks one.
    let mut picked = use_signal(|| false);
    use_effect(move || {
        let p = path.read().clone();
        if !*picked.peek() && !p.is_empty() {
            kind.set(kind_for(&p).key().to_string());
        }
    });
    let kinds: Vec<(String, String)> = KIND_ORDER
        .iter()
        .map(|k| (k.key().to_string(), k.label().to_string()))
        .collect();
    let c = control.clone();
    rsx! {
        form {
            class: "docs-form",
            "aria-label": "Link an artifact",
            novalidate: true,
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                if !c.enabled {
                    said.set(c.reason.clone());
                    return;
                }
                let (r, p, n) = (repo.read().clone(), path.read().clone(), name.read().clone());
                let msg = [repo_problem(&r), path_problem(&p), title_problem(&n)];
                let mut err = err;
                if let Some((i, m)) = msg.iter().enumerate().find(|(_, m)| !m.is_empty()) {
                    err.set(m.clone());
                    focus(["docs-link-repo", "docs-link-path", "docs-link-title"][i]);
                    return;
                }
                let k = DocKind::from_key(&kind.read()).unwrap_or(DocKind::Spec);
                send(store, said, err, busy, link_request(&feature, k, &r, &p, &n), "Artifact linked.", move || {
                    repo.set(String::new());
                    let mut path = path;
                    path.set(String::new());
                    name.set(String::new());
                });
            },
            h4 { "Link an artifact" }
            Labelled { id: "docs-link-kind", label: "Kind",
                select {
                    id: "docs-link-kind",
                    class: "field-select",
                    value: "{kind}",
                    onchange: move |e| {
                        picked.set(true);
                        kind.set(e.value());
                    },
                    for (v, l) in kinds {
                        option { key: "{v}", value: "{v}", selected: *kind.read() == v, "{l}" }
                    }
                }
            }
            Labelled { id: "docs-link-repo", label: "Repo",
                TextInput { id: "docs-link-repo", value: repo, placeholder: "owner/name" }
            }
            Labelled { id: "docs-link-path", label: "Path in the repo",
                TextInput { id: "docs-link-path", value: path, placeholder: "docs/design/retention.md" }
            }
            Labelled { id: "docs-link-title", label: "Title",
                TextInput { id: "docs-link-title", value: name, max: LIMIT_TITLE }
            }
            Submit { id: "docs-link-submit", label: "Link artifact", control, busy: busy(), err: err() }
        }
    }
}

fn doc_options(docs: &[DocRow]) -> Vec<(String, String)> {
    if docs.is_empty() {
        return vec![(String::new(), "No artifacts yet".into())];
    }
    docs.iter()
        .map(|d| (d.a.to_string(), d.path.clone()))
        .collect()
}

fn item_options(page: &DocsPage) -> Vec<(String, String)> {
    if page.items.is_empty() {
        return vec![(String::new(), "None yet".into())];
    }
    page.items
        .iter()
        .map(|i| (i.id.clone(), format!("{}  {}", i.id, i.title)))
        .collect()
}

#[component]
fn RelForm(feature: String, page: DocsPage, control: Control) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let docs = doc_options(&page.docs);
    let first = docs.first().map(|d| d.0.clone()).unwrap_or_default();
    let second = docs.get(1).map_or(first.clone(), |d| d.0.clone());
    let from = use_signal(|| first);
    let to = use_signal(|| second);
    let rel = use_signal(|| "references".to_string());
    let err = use_signal(String::new);
    let busy = use_signal(|| false);
    let ok = control.enabled && page.docs.len() > 1;
    let shown = if control.enabled && !ok {
        Control::no("Link at least two artifacts first.")
    } else {
        control.clone()
    };
    let rels: Vec<(String, String)> = RELS
        .iter()
        .map(|r| (r.key().to_string(), r.key().to_string()))
        .collect();
    let why = shown.reason.clone();
    rsx! {
        form {
            class: "docs-form",
            "aria-label": "Relate two artifacts",
            novalidate: true,
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                if !ok {
                    said.set(why.clone());
                    return;
                }
                let (f, t) = (from.read().clone(), to.read().clone());
                let mut err = err;
                if f == t {
                    err.set("Pick two different artifacts.".into());
                    return;
                }
                let (Ok(f), Ok(t)) = (f.parse(), t.parse()) else {
                    return;
                };
                let r = RelKind::from_key(&rel.read()).unwrap_or(RelKind::References);
                send(store, said, err, busy, rel_request(&feature, f, t, r), "Relation added.", || {});
            },
            h4 { "Relate two artifacts" }
            Labelled { id: "docs-rel-from", label: "This artifact",
                Pick { id: "docs-rel-from", value: from, options: docs.clone() }
            }
            Labelled { id: "docs-rel-kind", label: "Relation",
                Pick { id: "docs-rel-kind", value: rel, options: rels }
            }
            Labelled { id: "docs-rel-to", label: "That artifact",
                Pick { id: "docs-rel-to", value: to, options: docs }
            }
            Submit { id: "docs-rel-submit", label: "Add relation", control: shown, busy: busy(), err: err() }
        }
    }
}

#[component]
fn ItemForm(feature: String, page: DocsPage, control: Control) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let items = item_options(&page);
    let docs = doc_options(&page.docs);
    let item = use_signal(|| items[0].0.clone());
    let doc = use_signal(|| docs[0].0.clone());
    let role = use_signal(|| "changes".to_string());
    let section = use_signal(String::new);
    let err = use_signal(String::new);
    let busy = use_signal(|| false);
    let ok = control.enabled && !page.items.is_empty() && !page.docs.is_empty();
    let shown = if control.enabled && !ok {
        Control::no("The feature needs an item and an artifact first.")
    } else {
        control.clone()
    };
    let why = shown.reason.clone();
    rsx! {
        form {
            class: "docs-form",
            "aria-label": "Link an item to an artifact",
            novalidate: true,
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                if !ok {
                    said.set(why.clone());
                    return;
                }
                let Ok(a) = doc.read().parse() else {
                    return;
                };
                let r = if *role.read() == "reads" { DocRole::Reads } else { DocRole::Changes };
                let req = item_doc_request(&feature, &item.read(), a, r, &section.read());
                let mut section = section;
                send(store, said, err, busy, req, "Item linked to the artifact.", move || section.set(String::new()));
            },
            h4 { "Which item touches which artifact" }
            Labelled { id: "docs-item-item", label: "Item",
                Pick { id: "docs-item-item", value: item, options: items }
            }
            Labelled { id: "docs-item-doc", label: "Artifact",
                Pick { id: "docs-item-doc", value: doc, options: docs }
            }
            Labelled { id: "docs-item-role", label: "How",
                Pick {
                    id: "docs-item-role",
                    value: role,
                    options: vec![("changes".to_string(), "changes it".to_string()), ("reads".to_string(), "only reads it".to_string())],
                }
            }
            Labelled {
                id: "docs-item-section",
                label: "Section (optional)",
                hint: "A heading or definition name. Two items that change the same one are flagged.",
                TextInput { id: "docs-item-section", value: section, max: LIMIT_SECTION, hinted: true }
            }
            Submit { id: "docs-item-submit", label: "Link item to artifact", control: shown, busy: busy(), err: err() }
        }
    }
}

#[component]
fn EdgeForm(feature: String, page: DocsPage, control: Control) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let items = item_options(&page);
    let first = items[0].0.clone();
    let second = items.get(1).map_or(first.clone(), |i| i.0.clone());
    let item = use_signal(|| first);
    let on = use_signal(|| second);
    let why_text = use_signal(String::new);
    let err = use_signal(String::new);
    let busy = use_signal(|| false);
    let ok = control.enabled && page.items.len() > 1;
    let shown = if control.enabled && !ok {
        Control::no("The feature needs two items first.")
    } else {
        control.clone()
    };
    let why = shown.reason.clone();
    rsx! {
        form {
            class: "docs-form",
            "aria-label": "Add a dependency",
            novalidate: true,
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                if !ok {
                    said.set(why.clone());
                    return;
                }
                let (i, o) = (item.read().clone(), on.read().clone());
                let mut err = err;
                if i == o {
                    err.set("An item cannot wait for itself.".into());
                    return;
                }
                let req = edge_request(&feature, EdgeAct::Add, &i, &o, &why_text.read());
                let mut why_text = why_text;
                send(store, said, err, busy, req, "Dependency added.", move || why_text.set(String::new()));
            },
            h4 { "Add a dependency by hand" }
            Labelled { id: "docs-edge-item", label: "This item",
                Pick { id: "docs-edge-item", value: item, options: items.clone() }
            }
            Labelled { id: "docs-edge-on", label: "Waits for",
                Pick { id: "docs-edge-on", value: on, options: items }
            }
            Labelled { id: "docs-edge-why", label: "Why (optional)",
                TextInput { id: "docs-edge-why", value: why_text, max: LIMIT_WHY }
            }
            Submit { id: "docs-edge-submit", label: "Add dependency", control: shown, busy: busy(), err: err() }
        }
    }
}
