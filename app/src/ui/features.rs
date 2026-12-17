//! The Features view (docs/design/feature-spaces.md#the-dashboard): every feature with its light
//! and the first reason for it, and one feature's page: the conditions behind the light, its
//! decisions, proposals, thread, the work under it and its spec. Everything shown is a field the
//! log recorded; what a button may do comes from the tracker's page read, and the tracker still
//! decides.

use std::collections::BTreeMap;

use dioxus::prelude::*;

use super::Top;
use super::feature_dialogs::{self, FeatureDialogs, Said};
use super::panel::ItemLink;
use crate::app::{self, Auth, Conn, EditKind, FeatureDialog, Store, ViewerRead};
use crate::logic::feature_forms::{create_notice, form_controls, request_key};
use crate::logic::features::{
    Control, ControlContext, FeaturePage, LIMIT_RULING, LIMIT_THREAD, LIMIT_TITLE, PagePlan,
    PanelMode, ReasonKind, Ref, SIGNED_OUT, WriteBackState, approve_control, approve_plan_request,
    bytes_left_text, commit_meta, conditions, controls, entry_meta, field_problem, light_glyph,
    light_reason, light_word, page_meta, plan_after, plan_summary, proposal_rows, propose_request,
    publish_control, reserved_proposal, resolve_request, retry_request, row_meta, ruling_meta,
    ruling_problem, ruling_rows, safe_url, short_commit, sort_rows, spec_href, stale_text,
    thread_request, thread_rows, unpublished_read, work_summary,
};
use crate::logic::header::{light_changes, light_map};
use crate::logic::plain::plain;
use crate::logic::plural;
use crate::logic::stages::stage_label;
use crate::logic::views::encode_feature;
use crate::net;

/// The list, or one feature's page when the address names one.
#[component]
pub fn Features() -> Element {
    let store: Store = use_context();
    let feature = store.feature.read().clone();
    match feature {
        Some(id) => rsx! {
            FeatureView { key: "{id}", id }
        },
        None => rsx! {
            FeatureList {}
        },
    }
}

/// The address of feature `id`'s page, or of the list for None.
pub(super) fn feature_href(id: Option<&str>) -> String {
    let s = encode_feature(&net::current_search(), id);
    format!("?{s}")
}

/// Follows a feature link in the page, unless the click asks for a new tab.
pub(super) fn go(store: Store, e: &MouseEvent, id: Option<String>) {
    let m = e.modifiers();
    if m.ctrl() || m.meta() || m.shift() {
        return;
    }
    e.prevent_default();
    app::open_feature(store, id);
}

/// A light as a chip: a shape and a word, so it never rests on colour alone.
#[component]
pub(super) fn LightChip(light: String) -> Element {
    rsx! {
        span { class: "chip light", "data-light": "{light}",
            span { class: "light-glyph", aria_hidden: "true", "{light_glyph(&light)}" }
            "{light_word(&light)}"
        }
    }
}

#[component]
fn FeatureList() -> Element {
    let mut store: Store = use_context();
    let loading = matches!(*store.conn.read(), Conn::Loading { .. } | Conn::Setup);
    let person = match &*store.auth.read() {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    // Asked when the list opens, and again once the answer is a minute old.
    let ask = (person.clone(), *store.now.read());
    use_effect(use_reactive!(|ask| {
        let _ = ask;
        app::read_create_right(store);
    }));
    let right = store.create_right.read().clone();
    let right = right
        .as_ref()
        .filter(|r| Some(&r.person) == person.as_ref())
        .map(|r| &r.got);
    let notice = create_notice(person.is_some(), right);
    let dialog = store.feature_dialog.read().clone();
    let said = store.feature_said.read().clone();
    let create = rsx! {
        button {
            r#type: "button",
            id: "feature-new",
            class: "btn small primary",
            onclick: move |_| {
                let key = request_key(net::random_u64(), net::random_u64());
                store.feature_dialog.set(FeatureDialog::Create { key });
            },
            "New feature"
        }
    };
    let head = match &notice {
        None => create,
        Some(n) => rsx! {
            p { class: "note create-notice",
                "{n}"
                if person.is_none() {
                    " "
                    button {
                        r#type: "button",
                        class: "btn small ghost",
                        onclick: move |_| store.sign_in_open.set(true),
                        "Sign in"
                    }
                }
            }
        },
    };
    let snap = store.snap.read().clone();
    let rows = snap
        .as_ref()
        .map(|s| sort_rows(&s.features))
        .unwrap_or_default();
    let n = rows.len();
    rsx! {
        Top {
            title: "Features".to_string(),
            sub: "Each feature with its light and what holds it, the ones that need a person first.".to_string(),
        }
        if rows.is_empty() {
            section { class: "surface later",
                p { class: "title", if loading || snap.is_none() { "Reading the log" } else { "No features yet" } }
                p { class: "note",
                    "A feature holds one spec, its decisions and the work under it. A triager or above can create the first one."
                }
                p { class: "write-status", role: "status", "{said}" }
                if !loading && snap.is_some() {
                    div { class: "btns", {head} }
                }
            }
        } else {
            section { class: "surface",
                div { class: "row head",
                    p { class: "title", "Features" }
                    span { class: "chip", "{n}" }
                    span { class: "spacer" }
                    {head}
                }
                p { class: "write-status", role: "status", "{said}" }
                ul { class: "feature-rows", aria_label: "{plural(n, \"feature\", \"features\")}, most urgent first",
                    for f in rows {
                        li { key: "{f.id}", class: "feature-row-item",
                            a {
                                class: "feature-row",
                                id: "feature-row-{f.id}",
                                "data-feature": "{f.id}",
                                href: feature_href(Some(&f.id)),
                                onclick: {
                                    let id = f.id.clone();
                                    move |e: MouseEvent| go(store, &e, Some(id.clone()))
                                },
                                LightChip { light: f.light.light.clone() }
                                span { class: "feature-title", dir: "auto", "{f.name()}" }
                                span { class: "feature-why", "{light_reason(&f.light)}" }
                                span { class: "feature-meta", "{row_meta(&f)}" }
                            }
                        }
                    }
                }
            }
        }
        if let FeatureDialog::Create { key } = dialog {
            super::feature_forms::Create { key: "{key}", request_key: key.clone() }
        }
    }
}

/// What the signed-in person may do on `page`, as the feature page itself reads it: for the
/// editor's margin, which shows the page's own Accept and Reject.
pub(super) fn page_context(store: Store, page: &FeaturePage) -> ControlContext {
    let person = match &*store.auth.read() {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    let key = person.map(|p| app::viewer_key(&p, page));
    context(store, key.as_deref())
}

/// What the tracker said the signed-in person may do on this page, for `controls`.
fn context(store: Store, key: Option<&str>) -> ControlContext {
    let signed_in = key.is_some();
    let read = store.viewer_read.read();
    let here = key.is_some() && read.key() == key;
    ControlContext {
        signed_in,
        checking: signed_in && (!here || matches!(*read, ViewerRead::Checking(_))),
        viewer: match &*read {
            ViewerRead::Read(_, p) if here => Some(p.viewer.clone()),
            _ => None,
        },
    }
}

#[component]
fn FeatureView(id: String) -> Element {
    let mut store: Store = use_context();
    // A create lands here with what it did; the page says it once.
    let Said(said) = use_context_provider(|| Said(Signal::new(store.feature_said.peek().clone())));
    use_hook(move || {
        if !store.feature_said.peek().is_empty() {
            store.feature_said.set(String::new());
        }
    });
    let loading = matches!(*store.conn.read(), Conn::Loading { .. } | Conn::Setup);
    let person = match &*store.auth.read() {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    let page = app::feature_page(store, &id);
    let key = person
        .as_deref()
        .zip(page.as_ref())
        .map(|(p, f)| app::viewer_key(p, f));
    // Asked when the page opens, and again when the person or what their rights hang on moves.
    let want = (key.clone(), id.clone());
    use_effect(use_reactive!(|want| {
        if let (Some(k), id) = want {
            app::read_viewer(store, k, id);
        }
    }));
    // D, C and the palette's Publish and Propose come here, as the open page's own commands.
    let cmd_for = id.clone();
    use_effect(move || {
        let Some(cmd) = *store.feature_command.read() else {
            return;
        };
        store.feature_command.set(None);
        let Some(page) = app::feature_page(store, &cmd_for) else {
            return;
        };
        let person = match &*store.auth.peek() {
            Auth::SignedIn { person, .. } if store.tracker.peek().is_some() => Some(person.clone()),
            _ => None,
        };
        let key = person.map(|p| app::viewer_key(&p, &page));
        let ctx = context(store, key.as_deref());
        page_command(store, said, &page, &ctx, cmd);
    });
    let Some(page) = page else {
        return rsx! {
            Top { title: "Features".to_string(), sub: String::new() }
            section { class: "surface later",
                p { class: "title", if loading { "Reading the log" } else { "Feature unavailable" } }
                p { class: "note",
                    if loading {
                        "The feature shows once the log is read."
                    } else {
                        "The log has no feature {id}."
                    }
                }
                div { class: "btns",
                    a {
                        class: "btn",
                        href: feature_href(None),
                        onclick: move |e: MouseEvent| go(store, &e, None),
                        "All features"
                    }
                }
            }
        };
    };
    let ctx = context(store, key.as_deref());
    let forms = form_controls(&page, &ctx);
    let problem = match &*store.viewer_read.read() {
        ViewerRead::Failed(k, why) if Some(k.as_str()) == key.as_deref() => Some(why.clone()),
        _ => None,
    };
    let name = page.name();
    let tab = store.graph.read().tab;
    let graph_tab = tab == crate::logic::feature_graph::FeatureTab::Graph;
    let docs_tab = tab == crate::logic::feature_graph::FeatureTab::Artifacts;
    let spec_tab = tab == crate::logic::feature_graph::FeatureTab::Spec;
    rsx! {
        Top { title: "Features".to_string(), sub: "One feature: what holds its light, its decisions, proposals and thread.".to_string() }
        div { class: "feature-page",
            section { class: "surface feature-head",
                nav { class: "crumbs", aria_label: "Breadcrumb",
                    a {
                        href: feature_href(None),
                        onclick: move |e: MouseEvent| go(store, &e, None),
                        "Features"
                    }
                    " / "
                    span { "{name}" }
                }
                div { class: "feature-title-row",
                    h2 { class: "feature-name", id: "feature-name", tabindex: "-1", dir: "auto", "{name}" }
                    LightChip { light: page.light.light.clone() }
                    span { class: "note", "{light_reason(&page.light)}" }
                }
                p { class: "note", "{page_meta(&page)}" }
                div { class: "feature-edits",
                    Act {
                        id: "feature-owner".to_string(),
                        label: "Change owner\u{2026}".to_string(),
                        control: forms.owner.clone(),
                        busy: false,
                        onclick: move |_| store.feature_dialog.set(FeatureDialog::Edit(EditKind::Owner)),
                    }
                    Act {
                        id: "feature-budget".to_string(),
                        label: "Raise budget\u{2026}".to_string(),
                        control: forms.budget.clone(),
                        busy: false,
                        onclick: move |_| store.feature_dialog.set(FeatureDialog::Edit(EditKind::Budget)),
                    }
                }
                Why { control: forms.owner.clone() }
                if forms.budget.reason != forms.owner.reason {
                    Why { control: forms.budget.clone() }
                }
                p { class: "write-status", role: "status", "{said}" }
                if let Some(why) = problem {
                    p { class: "field-error", role: "alert", "Could not read what you may do: {why}" }
                }
                if person.is_none() {
                    p { class: "note",
                        "Reading only. "
                        button {
                            r#type: "button",
                            class: "btn small ghost",
                            onclick: move |_| store.sign_in_open.set(true),
                            "Sign in to act"
                        }
                    }
                }
            }
            super::feature_graph::FeatureTabs { id: page.id.clone(), items: page.items.len() }
            if graph_tab {
                super::feature_graph::GraphTab { id: page.id.clone() }
            } else if docs_tab {
                super::feature_docs::ArtifactsTab { id: page.id.clone() }
            } else if spec_tab {
                super::feature_docs::ArtifactsTab { id: page.id.clone(), spec: true }
            } else {
            div { class: "feature-cols",
                div { class: "feature-main",
                    Conditions { page: page.clone() }
                    for plan in page.plans.iter() {
                        Plan { key: "{plan.split}", feature: page.id.clone(), plan: plan.clone(), control: controls(&page, &ctx).approve }
                    }
                    Decisions { page: page.clone(), ctx: ctx.clone() }
                    Proposals { page: page.clone(), ctx: ctx.clone() }
                    Thread { page: page.clone(), ctx: ctx.clone() }
                }
                div { class: "feature-side",
                    Work { page: page.clone() }
                    Spec { page: page.clone(), ctx: ctx.clone() }
                    Lifecycle { page: page.clone(), ctx: ctx.clone() }
                }
            }
            }
            FeatureDialogs { page: page.clone() }
        }
    }
}

/// Moves the focus to the record a checklist line names.
fn focus_record(dom: String) {
    crate::dom::reveal(&dom);
}

fn ref_dom(r: &Ref) -> String {
    match r {
        Ref::Item(id) => format!("feature-item-{id}"),
        Ref::Proposal(n) => format!("proposal-{n}"),
        Ref::Entry(n) => format!("entry-{n}"),
        Ref::Ruling(n) => format!("ruling-{n}"),
    }
}

#[component]
fn Conditions(page: FeaturePage) -> Element {
    let list = conditions(&page.light);
    let items = page.items.clone();
    rsx! {
        section { class: "surface", aria_labelledby: "feature-light-title",
            h3 { class: "title", id: "feature-light-title", "Light" }
            ul { class: "conditions",
                for k in list {
                    li { key: "{k.key}", class: "condition", "data-ok": "{k.ok}",
                        span { class: "condition-mark", aria_hidden: "true", if k.ok { "✓" } else { "✗" } }
                        span { class: "sr-only", if k.ok { "Met: " } else { "Not met: " } }
                        span { "{k.text}" }
                        if !k.refs.is_empty() {
                            span { class: "condition-refs",
                                for (i , r) in k.refs.iter().take(8).enumerate() {
                                    span { key: "{r.label()}",
                                        if i > 0 { ", " }
                                        button {
                                            r#type: "button",
                                            class: "ref",
                                            title: "{r.label()}",
                                            onclick: {
                                                let dom = ref_dom(r);
                                                move |_| focus_record(dom.clone())
                                            },
                                            "{r.label_in(&items)}"
                                        }
                                    }
                                }
                                if k.refs.len() > 8 {
                                    " and {k.refs.len() - 8} more"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Runs one of the page's commands: the commit panel, publishing, the propose form or the
/// comment box. A command the tracker would refuse says why instead, as its button does.
fn page_command(
    store: Store,
    mut said: Signal<String>,
    page: &FeaturePage,
    ctx: &ControlContext,
    cmd: &str,
) {
    use crate::logic::feature_graph::{FeatureTab, GraphView};
    let c = controls(page, ctx);
    // The form and the comment box are on the overview.
    let to_overview = || {
        if store.graph.peek().tab != FeatureTab::Overview {
            app::set_graph(store, GraphView::default());
        }
    };
    match cmd {
        "comment" => {
            to_overview();
            crate::dom::focus("feature-comment");
        }
        "propose" if !c.propose.enabled => said.set(c.propose.reason.clone()),
        "propose" => {
            to_overview();
            crate::dom::open_fold("propose-fold");
            crate::dom::focus("propose-title");
        }
        "commit" if !c.commit.enabled => said.set(c.commit.reason.clone()),
        "commit" => {
            let finish = reserved_proposal(page).map(|p| p.p);
            feature_dialogs::open(
                store,
                page,
                FeatureDialog::Panel {
                    mode: if finish.is_some() {
                        PanelMode::Finish
                    } else {
                        PanelMode::Commit
                    },
                    ruling: None,
                    proposal: finish,
                },
            );
        }
        "publish" => {
            let p = publish_control(&c.publish, page);
            if p.enabled {
                feature_dialogs::open(store, page, FeatureDialog::Publish);
            } else {
                said.set(p.reason);
            }
        }
        _ => {}
    }
}

/// A button the tracker may refuse: disabled with its reason beside it when it is.
#[component]
fn Act(
    label: String,
    control: Control,
    busy: bool,
    onclick: EventHandler<()>,
    id: Option<String>,
    primary: Option<bool>,
) -> Element {
    let off = !control.enabled || busy;
    rsx! {
        button {
            r#type: "button",
            id,
            class: if primary == Some(true) { "btn small primary" } else { "btn small" },
            "aria-disabled": off.then_some("true"),
            title: (!control.reason.is_empty()).then(|| control.reason.clone()),
            onclick: move |_| {
                if !off {
                    onclick.call(());
                }
            },
            "{label}"
        }
    }
}

/// The reason a group of buttons is off, once under them. Signed out, the page says "Sign in to
/// act" once at the top, so the line stays empty.
#[component]
fn Why(control: Control) -> Element {
    if control.enabled || control.reason == SIGNED_OUT {
        return rsx! {};
    }
    rsx! {
        p { class: "hint control-reason", "{control.reason}" }
    }
}

/// The page's own writes: one at a time, and what the tracker said when it refused.
#[derive(Clone, Copy, PartialEq)]
struct Sending {
    busy: Signal<bool>,
    status: Signal<(String, bool)>,
    /// The component that made it, so a write it started finishes even when a redraw moves
    /// the button that sent it.
    scope: ScopeId,
}

impl Sending {
    fn new() -> Self {
        Sending {
            busy: use_signal(|| false),
            status: use_signal(|| (String::new(), false)),
            scope: dioxus::dioxus_core::current_scope_id(),
        }
    }

    /// Sends `r`, then says `done` or the refusal. `after` runs when it landed.
    fn send(
        mut self,
        store: Store,
        r: crate::logic::features::Request,
        doing: &str,
        done: String,
        after: impl FnOnce() + 'static,
    ) {
        if *self.busy.peek() {
            return;
        }
        self.busy.set(true);
        self.status.set((format!("{doing}..."), false));
        dioxus::dioxus_core::Runtime::current().in_scope(self.scope, || {
            spawn(async move {
                let r = app::feature_write(store, r).await;
                self.busy.set(false);
                match r {
                    Ok(()) => {
                        self.status.set((done, false));
                        after();
                    }
                    Err(why) => self.status.set((why, true)),
                }
            });
        });
    }
}

#[component]
fn Status(sending: Sending) -> Element {
    let (text, bad) = sending.status.read().clone();
    rsx! {
        p { class: "write-status", role: "status", "data-tone": bad.then_some("bad"), "{text}" }
    }
}

#[component]
fn Decisions(page: FeaturePage, ctx: ControlContext) -> Element {
    let store: Store = use_context();
    let sending = Sending::new();
    let rows = ruling_rows(&page, &ctx);
    let c = controls(&page, &ctx);
    let finish = reserved_proposal(&page).map(|p| p.p);
    let current: Vec<_> = rows.iter().filter(|r| r.current).collect();
    let replaced: Vec<_> = rows.iter().filter(|r| !r.current).collect();
    let feature = page.id.clone();
    let ruling = |r: &crate::logic::features::RulingRow| {
        let n = r.ruling.n;
        let wb = r.writeback.map(|w| {
            let url = match &w.state {
                WriteBackState::Posted { url, .. } => safe_url(url),
                _ => None,
            };
            let state = match &w.state {
                WriteBackState::Queued => "queued",
                WriteBackState::Posted { .. } => "posted",
                WriteBackState::Failed { .. } => "failed",
            };
            (crate::logic::features::writeback_text(Some(w)), url, state)
        });
        let feature = feature.clone();
        rsx! {
            li { key: "{n}", class: if r.current { "ruling" } else { "ruling replaced-ruling" }, id: "ruling-{n}", tabindex: "-1",
                p { class: "ruling-head",
                    strong { "D{n}" }
                    " "
                    if r.current {
                        span { class: "ruling-title", dir: "auto", "{plain(&r.ruling.title)}" }
                    } else {
                        s { class: "ruling-title", dir: "auto", "{plain(&r.ruling.title)}" }
                    }
                    if let Some(to) = r.replacement {
                        " replaced by "
                        button {
                            r#type: "button",
                            class: "ref",
                            onclick: { let n = to.n; move |_| focus_record(format!("ruling-{n}")) },
                            "D{to.n}"
                        }
                    }
                }
                p { class: "ruling-text", dir: "auto", "{plain(&r.ruling.text)}" }
                p { class: "ruling-meta", "{ruling_meta(r.ruling)}" }
                if let Some(sc) = r.supersede.clone() {
                    p { class: "entry-acts",
                        Act {
                            id: format!("supersede-{n}"),
                            label: "Supersede".to_string(),
                            control: sc,
                            busy: false,
                            onclick: {
                                let page = page.clone();
                                move |_| feature_dialogs::open(store, &page, FeatureDialog::Panel {
                                    mode: PanelMode::Supersede,
                                    ruling: Some(n),
                                    proposal: None,
                                })
                            },
                        }
                    }
                }
                if let Some((text, url, state)) = wb {
                    p { class: "writeback", "data-state": state,
                        span { "{text} " }
                        if let Some(url) = url {
                            a { href: "{url}", target: "_blank", rel: "noopener", "View comment" }
                        }
                        if let Some(c) = r.retry.clone() {
                            " "
                            Act {
                                label: "Retry".to_string(),
                                control: c,
                                busy: *sending.busy.read(),
                                onclick: move |_| sending.send(
                                    store,
                                    retry_request(&feature, n),
                                    "Asking ingest to post it again",
                                    format!("Asked ingest to post D{n} again."),
                                    || {},
                                ),
                            }
                        }
                    }
                }
            }
        }
    };
    rsx! {
        section { class: "surface", aria_labelledby: "feature-decisions-title",
            div { class: "section-head",
                h3 { class: "title", id: "feature-decisions-title", "Decisions " span { class: "count", "{current.len()}" } }
                Act {
                    id: "feature-commit".to_string(),
                    primary: true,
                    label: match finish {
                        Some(p) => format!("Finish the decision for P{p}"),
                        None => "Commit decision".to_string(),
                    },
                    control: c.commit.clone(),
                    busy: false,
                    onclick: {
                        let page = page.clone();
                        move |_| feature_dialogs::open(store, &page, FeatureDialog::Panel {
                            mode: if finish.is_some() { PanelMode::Finish } else { PanelMode::Commit },
                            ruling: None,
                            proposal: finish,
                        })
                    },
                }
            }
            Why { control: c.commit.clone() }
            if current.is_empty() {
                p { class: "empty", "No decision committed yet." }
            } else {
                ul { class: "rulings",
                    for r in current.iter() {
                        {ruling(r)}
                    }
                }
            }
            if !replaced.is_empty() {
                details { class: "replaced",
                    summary { "Replaced decisions ({replaced.len()})" }
                    ul { class: "rulings",
                        for r in replaced.iter() {
                            {ruling(r)}
                        }
                    }
                }
            }
            Status { sending }
        }
    }
}

#[component]
fn Proposals(page: FeaturePage, ctx: ControlContext) -> Element {
    let store: Store = use_context();
    let rows = proposal_rows(&page, &ctx);
    let open: Vec<_> = rows.iter().filter(|r| r.open).collect();
    let decided: Vec<_> = rows.iter().filter(|r| !r.open).collect();
    let c = controls(&page, &ctx);
    let item = |r: &crate::logic::features::ProposalRow| {
        let p = r.proposal;
        let url = match &p.source {
            Some(crate::logic::features::ProposalSource::Upstream { url, .. }) => safe_url(url),
            _ => None,
        };
        let state = if r.open {
            "open"
        } else if r.became.is_some() {
            "accepted"
        } else {
            "rejected"
        };
        let tail = match (r.became, r.open) {
            (Some(n), _) => format!(" (accepted as D{n})"),
            (None, true) => String::new(),
            (None, false) => " (rejected)".into(),
        };
        rsx! {
            li { key: "{p.p}", class: "proposal", id: "proposal-{p.p}", tabindex: "-1", "data-state": state,
                p { class: "ruling-head", strong { "P{p.p}" } " " span { dir: "auto", "{plain(&p.title)}" } "{tail}" }
                p { class: "ruling-text", dir: "auto", "{plain(&p.text)}" }
                p { class: "ruling-meta",
                    "{r.source}"
                    if let Some(sec) = &p.section {
                        " \u{b7} about "
                        code { "#{plain(sec)}" }
                    }
                    if let Some(url) = url {
                        " \u{b7} "
                        a { href: "{url}", target: "_blank", rel: "noopener", "source comment" }
                    }
                }
                if !r.flag.is_empty() {
                    p { class: "source-flag", "{r.flag}" }
                }
                if r.open {
                    p { class: "entry-acts",
                        Act {
                            id: format!("accept-{}", p.p),
                            label: "Accept".to_string(),
                            control: r.accept.clone(),
                            busy: false,
                            onclick: {
                                let (page, n) = (page.clone(), p.p);
                                move |_| feature_dialogs::open(store, &page, FeatureDialog::Panel {
                                    mode: PanelMode::Accept,
                                    ruling: None,
                                    proposal: Some(n),
                                })
                            },
                        }
                        Act {
                            id: format!("reject-{}", p.p),
                            label: "Reject".to_string(),
                            control: r.reject.clone(),
                            busy: false,
                            onclick: {
                                let (page, n) = (page.clone(), p.p);
                                move |_| feature_dialogs::open(store, &page, FeatureDialog::Reason {
                                    kind: ReasonKind::Reject,
                                    proposal: Some(n),
                                })
                            },
                        }
                    }
                }
            }
        }
    };
    rsx! {
        section { class: "surface", aria_labelledby: "feature-proposals-title",
            h3 { class: "title", id: "feature-proposals-title", "Proposals " span { class: "count", "{open.len()}" } }
            if !open.is_empty() {
                Why { control: c.accept.clone() }
            }
            if open.is_empty() {
                p { class: "empty", "No open proposals." }
            } else {
                ul { class: "proposals",
                    for r in open.iter() {
                        {item(r)}
                    }
                }
            }
            if !decided.is_empty() {
                details { class: "replaced",
                    summary { "Decided proposals ({decided.len()})" }
                    ul { class: "proposals",
                        for r in decided.iter() {
                            {item(r)}
                        }
                    }
                }
            }
            // Folded: most visits read the proposals, and an open form pushed them down.
            details { class: "propose-fold", id: "propose-fold",
                summary { class: "btn small", "Propose a decision…" }
                ProposeForm { feature: page.id.clone(), control: c.propose }
            }
        }
    }
}

/// The byte counter under a field.
#[component]
pub(super) fn Counter(id: String, text: String, max: usize) -> Element {
    let (words, over) = bytes_left_text(&text, max);
    rsx! {
        span { class: "hint", id: "{id}", "data-tone": over.then_some("bad"), "{words}" }
    }
}

#[component]
fn ProposeForm(feature: String, control: Control) -> Element {
    let store: Store = use_context();
    let sending = Sending::new();
    let mut title = use_signal(String::new);
    let mut text = use_signal(String::new);
    let mut problem = use_signal(String::new);
    let off = !control.enabled || *sending.busy.read();
    let mut submit = move |feature: String| {
        if off {
            return;
        }
        let (t, x) = (title.peek().clone(), text.peek().clone());
        if let Some(why) = ruling_problem(&t, &x) {
            problem.set(why);
            return;
        }
        problem.set(String::new());
        sending.send(
            store,
            propose_request(&feature, &t, &x),
            "Proposing",
            "Proposed a decision.".into(),
            move || {
                title.set(String::new());
                text.set(String::new());
            },
        );
    };
    rsx! {
        form {
            class: "write-form feature-form",
            aria_labelledby: "propose-heading",
            onsubmit: {
                let feature = feature.clone();
                move |e: FormEvent| {
                    e.prevent_default();
                    submit(feature.clone());
                }
            },
            h4 { class: "sub-title sr-only", id: "propose-heading", "Propose a decision" }
            p { class: "note", "A proposal commits nothing. The owner or a decider accepts or rejects it." }
            div { class: "field",
                label { class: "field-label", r#for: "propose-title", "Title" }
                input {
                    id: "propose-title",
                    r#type: "text",
                    autocomplete: "off",
                    "aria-describedby": "propose-title-count propose-error",
                    value: "{title}",
                    onfocus: move |_| super::palette::typing(store, true),
                    onblur: move |_| super::palette::typing(store, false),
                    oninput: move |e| title.set(e.value()),
                }
                Counter { id: "propose-title-count", text: title.read().clone(), max: LIMIT_TITLE }
            }
            div { class: "field",
                label { class: "field-label", r#for: "propose-text", "What it decides" }
                textarea {
                    id: "propose-text",
                    rows: "3",
                    "aria-describedby": "propose-text-count propose-error",
                    value: "{text}",
                    onfocus: move |_| super::palette::typing(store, true),
                    onblur: move |_| super::palette::typing(store, false),
                    oninput: move |e| text.set(e.value()),
                }
                Counter { id: "propose-text-count", text: text.read().clone(), max: LIMIT_RULING }
            }
            div { class: "inbox-row",
                button {
                    r#type: "submit",
                    class: "btn small primary",
                    "aria-disabled": off.then_some("true"),
                    title: (!control.reason.is_empty()).then(|| control.reason.clone()),
                    "Propose"
                }
                if !control.enabled {
                    span { class: "hint", "{control.reason}" }
                }
            }
            p { class: "field-error", id: "propose-error", role: "alert", "{problem}" }
            Status { sending }
        }
    }
}

#[component]
fn Thread(page: FeaturePage, ctx: ControlContext) -> Element {
    let store: Store = use_context();
    let sending = Sending::new();
    let mut reply = use_signal(|| None::<u32>);
    let c = controls(&page, &ctx);
    let feature = page.id.clone();
    let rows: Vec<_> = thread_rows(&page.thread)
        .into_iter()
        .map(|(e, d)| (e.clone(), d))
        .collect();
    let open_q = page
        .thread
        .iter()
        .any(|e| e.kind == "question" && e.resolved.is_none());
    rsx! {
        section { class: "surface", aria_labelledby: "feature-thread-title",
            h3 { class: "title", id: "feature-thread-title", "Thread " span { class: "count", "{page.thread.len()}" } }
            if open_q && !c.resolve.enabled {
                p { class: "hint", "{c.resolve.reason}" }
            }
            if rows.is_empty() {
                p { class: "empty", "Nothing said yet." }
            } else {
                ul { class: "thread",
                    for (e , depth) in rows {
                        li {
                            key: "{e.n}",
                            class: "thread-entry",
                            id: "entry-{e.n}",
                            tabindex: "-1",
                            "data-kind": "{e.kind}",
                            "data-depth": "{depth}",
                            p { class: "ruling-meta", strong { "{plain(&e.by)}" } " {entry_meta(&e)}" }
                            p { class: "thread-text", dir: "auto",
                                match &e.text {
                                    Some(t) => rsx! { "{plain(t)}" },
                                    None => rsx! { span { class: "hint", "(text not read)" } },
                                }
                            }
                            div { class: "entry-acts",
                                if e.kind != "finding" {
                                    button {
                                        r#type: "button",
                                        class: "btn small ghost",
                                        onclick: { let n = e.n; move |_| {
                                            reply.set(Some(n));
                                            crate::dom::focus("feature-comment");
                                        } },
                                        "Reply"
                                    }
                                }
                                if e.kind == "question" && e.resolved.is_none() {
                                    Act {
                                        label: "Resolve".to_string(),
                                        control: c.resolve.clone(),
                                        busy: *sending.busy.read(),
                                        onclick: {
                                            let (feature, n) = (feature.clone(), e.n);
                                            move |_| sending.send(
                                                store,
                                                resolve_request(&feature, n),
                                                "Resolving",
                                                format!("Resolved #{n}."),
                                                || {},
                                            )
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Status { sending }
            CommentForm { feature: page.id.clone(), control: c.comment, reply }
        }
    }
}

#[component]
fn CommentForm(feature: String, control: Control, reply: Signal<Option<u32>>) -> Element {
    let store: Store = use_context();
    let sending = Sending::new();
    let mut text = use_signal(String::new);
    let mut question = use_signal(|| false);
    let mut problem = use_signal(String::new);
    let off = !control.enabled || *sending.busy.read();
    let mut reply = reply;
    let mut submit = move |feature: String| {
        if off {
            return;
        }
        let t = text.peek().clone();
        if let Some(why) = field_problem("comment", &t, LIMIT_THREAD) {
            problem.set(why);
            return;
        }
        problem.set(String::new());
        let q = *question.peek();
        let to = *reply.peek();
        sending.send(
            store,
            thread_request(&feature, q, &t, to),
            "Sending",
            if q { "Asked." } else { "Commented." }.into(),
            move || {
                text.set(String::new());
                question.set(false);
                reply.set(None);
            },
        );
    };
    let replying = *reply.read();
    rsx! {
        form {
            class: "write-form feature-form",
            aria_label: "Comment on the feature",
            onsubmit: {
                let feature = feature.clone();
                move |e: FormEvent| {
                    e.prevent_default();
                    submit(feature.clone());
                }
            },
            if let Some(n) = replying {
                p { class: "note",
                    "Replying to #{n}. "
                    button { r#type: "button", class: "btn small ghost", onclick: move |_| reply.set(None), "Not a reply" }
                }
            }
            div { class: "field",
                label { class: "field-label", r#for: "feature-comment", "Comment" }
                textarea {
                    id: "feature-comment",
                    rows: "3",
                    "aria-describedby": "feature-comment-count feature-comment-error",
                    value: "{text}",
                    onfocus: move |_| super::palette::typing(store, true),
                    onblur: move |_| super::palette::typing(store, false),
                    oninput: move |e| text.set(e.value()),
                }
                Counter { id: "feature-comment-count", text: text.read().clone(), max: LIMIT_THREAD }
            }
            div { class: "inbox-row",
                label { class: "choice",
                    input {
                        r#type: "checkbox",
                        checked: *question.read(),
                        onchange: move |e| question.set(e.checked()),
                    }
                    "Ask it as a question, which holds the light until a decider resolves it"
                }
            }
            div { class: "inbox-row",
                button {
                    r#type: "submit",
                    class: "btn small primary",
                    "aria-disabled": off.then_some("true"),
                    title: (!control.reason.is_empty()).then(|| control.reason.clone()),
                    if *question.read() { "Ask" } else { "Comment" }
                }
                if !control.enabled {
                    span { class: "hint", "{control.reason}" }
                }
            }
            p { class: "field-error", id: "feature-comment-error", role: "alert", "{problem}" }
            Status { sending }
        }
    }
}

/// A split's plan before anything in it runs: its items in order, what each waits on, and the
/// budget after them, with the decider's Approve (docs/work-tracker.md#approving-the-plan).
#[component]
fn Plan(feature: String, plan: PagePlan, control: Control) -> Element {
    let store: Store = use_context();
    let sending = Sending::new();
    let control = approve_control(&control, &plan);
    let busy = *sending.busy.read();
    let dom = format!("feature-plan-{}", plan.split);
    rsx! {
        section { class: "surface", aria_labelledby: "{dom}-title",
            h3 { class: "title", id: "{dom}-title", "Plan to approve " span { class: "count", "{plan.items.len()}" } }
            p { class: "note", dir: "auto", "{plain(&plan.title)}: {plan_summary(&plan)}" }
            if !plan.items.is_empty() {
                ol { class: "feature-items",
                    for i in plan.items.iter() {
                        li { key: "{i.id}", class: "feature-item",
                            div { class: "feature-item-head",
                                ItemLink { id: i.id.clone(), label: (!i.title.trim().is_empty()).then(|| plain(&i.title)) }
                            }
                            span { class: "ruling-meta", "{i.work.replace('_', \" \")} \u{b7} {plan_after(&plan, i)}" }
                        }
                    }
                }
            }
            p { class: "hint",
                "Nothing in it runs until it is approved. To plan again, close the split item and publish the spec again with a new split."
            }
            div { class: "btns",
                Act {
                    id: format!("{dom}-approve"),
                    label: "Approve the plan".to_string(),
                    control: control.clone(),
                    busy,
                    primary: true,
                    onclick: {
                        let (feature, split) = (feature.clone(), plan.split.clone());
                        move |_| sending.send(
                            store,
                            approve_plan_request(&feature, &split),
                            "Approving the plan",
                            "Approved. Its items start as their order allows.".into(),
                            || {},
                        )
                    },
                }
            }
            Why { control }
            Status { sending }
        }
    }
}

#[component]
fn Work(page: FeaturePage) -> Element {
    let n = page.items.len();
    rsx! {
        section { class: "surface", aria_labelledby: "feature-work-title",
            h3 { class: "title", id: "feature-work-title", "Work under it " span { class: "count", "{n}" } }
            p { class: "note", "{work_summary(&page.items, &page.light)}" }
            if page.items.is_empty() {
                p { class: "empty", "Nothing is built yet." }
            } else {
                ul { class: "feature-items",
                    for i in page.items.iter() {
                        li { key: "{i.id}", class: "feature-item", id: "feature-item-{i.id}", tabindex: "-1",
                            div { class: "feature-item-head",
                                ItemLink { id: i.id.clone(), label: (!i.title.trim().is_empty()).then(|| plain(&i.title)) }
                            }
                            span { class: "ruling-meta",
                                "{i.work.replace('_', \" \")} \u{b7} "
                                {i.stage.as_deref().map(stage_label).unwrap_or_else(|| "unknown".into())}
                                if let Some(h) = &i.holder {
                                    " \u{b7} held by {plain(h)}"
                                }
                            }
                            if i.stale.is_some() {
                                span { class: "stale-label", "{stale_text(i)}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Spec(page: FeaturePage, ctx: ControlContext) -> Element {
    let mut store: Store = use_context();
    let publish = publish_control(&controls(&page, &ctx).publish, &page);
    let link_spec = form_controls(&page, &ctx).link_spec;
    let now = *store.now.read();
    let newest = page.published.last();
    let link = page.spec.as_ref().and_then(|s| {
        spec_href(
            page.source.as_deref(),
            &s.repo,
            &s.path,
            newest.map(|c| c.commit.as_str()),
        )
    });
    rsx! {
        section { class: "surface", aria_labelledby: "feature-spec-title",
            div { class: "section-head",
                h3 { class: "title", id: "feature-spec-title", "Spec" }
                Act {
                    id: "feature-link-spec".to_string(),
                    label: if page.spec.is_some() { "Change spec file\u{2026}".to_string() } else { "Link spec\u{2026}".to_string() },
                    control: link_spec.clone(),
                    busy: false,
                    onclick: move |_| store.feature_dialog.set(FeatureDialog::Edit(EditKind::LinkSpec)),
                }
                Act {
                    id: "feature-publish".to_string(),
                    label: match unpublished_read(&page) {
                        Some(c) => format!("Publish {}\u{2026}", short_commit(c)),
                        None => "Publish commit\u{2026}".to_string(),
                    },
                    control: publish.clone(),
                    busy: false,
                    onclick: {
                        let page = page.clone();
                        move |_| feature_dialogs::open(store, &page, FeatureDialog::Publish)
                    },
                }
            }
            Why { control: link_spec.clone() }
            if publish.reason != link_spec.reason {
                Why { control: publish.clone() }
            }
            match &page.spec {
                Some(s) => rsx! {
                    p { class: "spec-line",
                        code { "{plain(&s.path)}" }
                        " in {plain(&s.repo)}"
                        match newest {
                            Some(c) => rsx! { " at {short_commit(&c.commit)}" },
                            None => rsx! { ", nothing published yet" },
                        }
                        if let Some(url) = link {
                            " "
                            a { href: "{url}", target: "_blank", rel: "noopener", "Open on GitHub" }
                        }
                    }
                    div { class: "btns",
                        button {
                            class: "btn small",
                            r#type: "button",
                            id: "feature-edit-spec",
                            onclick: move |_| app::set_graph(store, crate::logic::feature_graph::GraphView {
                                tab: crate::logic::feature_graph::FeatureTab::Spec,
                                ..Default::default()
                            }),
                            "Edit the spec"
                        }
                    }
                },
                None => rsx! { p { class: "empty", "No spec file is linked yet." } },
            }
            if !page.published.is_empty() {
                ol { class: "commits", reversed: true,
                    for c in page.published.iter().rev() {
                        li { key: "{c.commit}",
                            code { "{short_commit(&c.commit)}" }
                            " {commit_meta(c, now)}"
                        }
                    }
                }
            }
            if !page.published.is_empty() {
                super::spec_diff::SpecCompare { page: page.clone(), signed_in: ctx.signed_in }
            }
        }
    }
}

/// Closing the feature, or reopening a closed one.
#[component]
fn Lifecycle(page: FeaturePage, ctx: ControlContext) -> Element {
    let store: Store = use_context();
    let c = controls(&page, &ctx);
    let (label, control, kind) = match page.closed {
        Some(_) => ("Reopen feature", c.reopen, ReasonKind::Reopen),
        None => ("Close feature", c.close, ReasonKind::Close),
    };
    rsx! {
        section { class: "surface feature-foot", aria_label: "Close or reopen",
            p { class: "note",
                if page.closed.is_some() {
                    "This feature is closed. Reopening it takes new decisions, proposals and thread entries again."
                } else {
                    "Closing stops new decisions, proposals and thread entries until it is reopened."
                }
            }
            Act {
                id: "feature-close".to_string(),
                label: label.to_string(),
                control: control.clone(),
                busy: false,
                onclick: {
                    let page = page.clone();
                    move |_| feature_dialogs::open(store, &page, FeatureDialog::Reason { kind, proposal: None })
                },
            }
            Why { control }
        }
    }
}

/// Home's feature lights: the viewer's red features and why each is red, and how many others of
/// theirs are not. Hidden for a viewer with no feature.
#[component]
pub(super) fn FeatureLights() -> Element {
    let store: Store = use_context();
    let person = match &*store.auth.read() {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    let rows = store
        .snap
        .read()
        .as_ref()
        .map(|s| s.features.clone())
        .unwrap_or_default();
    // Asked again when another person's record moves an owner, a close or the set of features.
    let key = person.as_ref().filter(|_| !rows.is_empty()).map(|p| {
        let stamp: Vec<String> = rows
            .iter()
            .map(|f| format!("{}|{}|{}", f.id, f.owner, if f.closed { "c" } else { "o" }))
            .collect();
        format!("{p}|{}", stamp.join(","))
    });
    use_effect(use_reactive!(|key| {
        if let Some(k) = key {
            app::read_mine(store, k);
        }
    }));
    // Says "Retention is now red" when one of the viewer's features changes light. The first
    // reading only sets what was seen, so a page load announces nothing.
    let mut seen = use_signal(|| None::<BTreeMap<String, String>>);
    let mut said = use_signal(String::new);
    let mine = store.mine.read().clone();
    let tied: Vec<String> = match &key {
        Some(k) if mine.key == *k => mine.ids.clone(),
        _ => Vec::new(),
    };
    let lights = person.as_ref().map(|p| light_map(&rows, p, &tied));
    let changes = match (&person, &*seen.peek()) {
        (Some(p), Some(before)) => light_changes(before, &rows, p, &tied),
        _ => Vec::new(),
    };
    use_effect(use_reactive!(|lights, changes| {
        if !changes.is_empty() {
            said.set(format!("{}.", changes.join(". ")));
        }
        seen.set(lights);
    }));
    let announce = rsx! {
        p { class: "sr-only", role: "status", "{said}" }
    };
    let (Some(person), Some(key)) = (person, key) else {
        return announce;
    };
    let (red, calm) = crate::logic::features::feature_lights(&rows, &person, &tied);
    if red.is_empty() && calm == 0 {
        return announce;
    }
    rsx! {
        {announce}
        section { class: "surface span-12 home-lights", aria_labelledby: "home-lights-title",
            div { class: "row head",
                div {
                    p { class: "title", id: "home-lights-title", "Feature lights" }
                    p { class: "note", "Features you own, decide or hold work under, and why each red one is red" }
                }
                if !red.is_empty() {
                    span { class: "chip", "data-tone": "bad", "{red.len()} red" }
                }
            }
            if red.is_empty() {
                p { class: "empty", "None of your features is red." }
            } else {
                ul { class: "home-lights-list",
                    for f in red {
                        li { key: "{f.id}", class: "home-light",
                            LightChip { light: "red".to_string() }
                            a {
                                class: "home-light-title",
                                href: feature_href(Some(&f.id)),
                                onclick: {
                                    let id = f.id.clone();
                                    move |e: MouseEvent| go(store, &e, Some(id.clone()))
                                },
                                "{f.title}"
                            }
                            span { class: "feature-why", "{f.reasons.join(\", \")}" }
                        }
                    }
                }
            }
            if calm > 0 {
                p { class: "note",
                    {format!("{} of yours {} not red.", plural(calm, "other feature", "other features"), if calm == 1 { "is" } else { "are" })}
                }
            }
            if mine.key == key && mine.truncated {
                p { class: "note", "The tracker names the first 200 features you decide, so a few may be missing here." }
            }
            if let Some(why) = mine.problem.as_ref().filter(|_| mine.key == key) {
                p { class: "note", "Features you may decide are not listed: {why}" }
            }
        }
    }
}
