//! A feature page's dialogs, from the TypeScript page's `feature-dialogs.ts`: the commit panel
//! (commit, supersede, accept, and writing the decision for an accepted proposal), publishing a
//! spec commit with what it would do, and the reason box for reject, close and reopen. Each
//! sends its own request with the viewer's token, shows the tracker's refusal in place and keeps
//! what was typed.

use dioxus::prelude::*;

use super::features::Counter;
use crate::app::{self, EditKind, FeatureDialog, Store, ViewerRead};
use crate::logic::features::{
    BuiltItem, FeaturePage, LIMIT_REASON, LIMIT_RULING, LIMIT_TITLE, Moved, PanelMode, ReasonKind,
    close_request, commit_from, field_problem, marker_covers, moved_rulings, panel_copy,
    panel_request, panel_said, preview_lines, publish_request, publish_start, published_said,
    read_readiness, reason_copy, reject_request, short_commit, ticks_from,
};
use crate::logic::plain::plain;

/// The page's own line for what a dialog did, read by the page's status.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Said(pub Signal<String>);

/// The id of the button that opened `d`, so closing it puts the focus back there.
pub(super) fn opener_id(d: &FeatureDialog) -> String {
    match d {
        FeatureDialog::Panel {
            mode: PanelMode::Supersede,
            ruling,
            ..
        } => format!("supersede-{}", ruling.unwrap_or_default()),
        FeatureDialog::Panel {
            mode: PanelMode::Accept,
            proposal,
            ..
        } => format!("accept-{}", proposal.unwrap_or_default()),
        FeatureDialog::Panel { .. } => "feature-commit".into(),
        FeatureDialog::Publish => "feature-publish".into(),
        FeatureDialog::Reason {
            kind: ReasonKind::Reject,
            proposal,
        } => format!("reject-{}", proposal.unwrap_or_default()),
        FeatureDialog::Reason { .. } => "feature-close".into(),
        FeatureDialog::Create { .. } => "feature-new".into(),
        FeatureDialog::Edit(EditKind::LinkSpec) => "feature-link-spec".into(),
        FeatureDialog::Edit(EditKind::Owner) => "feature-owner".into(),
        FeatureDialog::Edit(EditKind::Budget) => "feature-budget".into(),
        FeatureDialog::None => String::new(),
    }
}

pub(super) fn focus(id: &str) {
    crate::dom::focus(id);
}

/// Closes the dialog and gives the focus back to the button that opened it.
pub(super) fn close(mut store: Store) {
    let back = opener_id(&store.feature_dialog.peek());
    store.feature_dialog.set(FeatureDialog::None);
    if store.write_here.peek().is_some() {
        store.write_here.set(None);
    }
    if !back.is_empty() {
        focus(&back);
    }
}

/// Opens `d`. The commit panel reads the tracker again first, so its built list is current.
pub(super) fn open(mut store: Store, page: &FeaturePage, d: FeatureDialog) {
    if matches!(d, FeatureDialog::Panel { .. })
        && let Some(person) = app::signed_in(store)
    {
        app::reread_viewer(store, app::viewer_key(&person, page), page.id.clone());
    }
    store.feature_dialog.set(d);
}

/// The open dialog for `page`, if any.
#[component]
pub(super) fn FeatureDialogs(page: FeaturePage) -> Element {
    let store: Store = use_context();
    let d = store.feature_dialog.read().clone();
    match d {
        FeatureDialog::None => rsx! {},
        FeatureDialog::Panel {
            mode,
            ruling,
            proposal,
        } => {
            // A finish names the reserved proposal; the others name what they were opened on.
            let proposal = match mode {
                PanelMode::Finish => page.reserved,
                _ => proposal,
            };
            let built = match &*store.viewer_read.read() {
                ViewerRead::Read(_, p) => Some(p.built.clone()),
                _ => None,
            };
            rsx! { Panel { key: "{mode:?}-{ruling:?}-{proposal:?}", page, mode, ruling, proposal, built } }
        }
        FeatureDialog::Publish => rsx! { Publish { page } },
        FeatureDialog::Reason { kind, proposal } => {
            rsx! { Reason { key: "{kind:?}-{proposal:?}", page, kind, proposal } }
        }
        FeatureDialog::Edit(kind) => {
            rsx! { super::feature_forms::Edit { key: "{kind:?}", page, kind } }
        }
        // New feature opens from the list.
        FeatureDialog::Create { .. } => rsx! {},
    }
}

/// The scrim and the box. Escape and a press outside close it.
#[component]
pub(super) fn Shell(
    title: String,
    labelled: String,
    described: Option<String>,
    wide: bool,
    children: Element,
) -> Element {
    let store: Store = use_context();
    rsx! {
        div { class: "scrim", onclick: move |_| close(store) }
        div {
            class: if wide { "dialog surface feature-dialog wide" } else { "dialog surface feature-dialog" },
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "{labelled}",
            "aria-describedby": described,
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Escape {
                    e.stop_propagation();
                    close(store);
                }
            },
            h2 { id: "{labelled}", class: "title", dir: "auto", "{title}" }
            {children}
        }
    }
}

/// The submit button: held while the write is out, so a second press cannot send twice.
#[component]
pub(super) fn Go(label: String, busy: bool, danger: bool) -> Element {
    rsx! {
        button {
            r#type: "submit",
            class: if danger { "btn danger" } else { "btn primary" },
            "aria-disabled": busy.then_some("true"),
            if busy { "Sending\u{2026}" } else { "{label}" }
        }
    }
}

pub(super) fn typing(store: Store, on: bool) {
    super::palette::typing(store, on);
}

/// The commit panel: title, text, the built items to mark stale, and a preview of the text that
/// is frozen once committed.
#[component]
fn Panel(
    page: FeaturePage,
    mode: PanelMode,
    ruling: Option<u32>,
    proposal: Option<u32>,
    built: Option<Vec<BuiltItem>>,
) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let ruling_rec = ruling.and_then(|n| page.rulings.iter().find(|r| r.n == n).cloned());
    let proposal_rec = proposal.and_then(|n| page.proposals.iter().find(|p| p.p == n).cloned());
    let seed = ruling_rec
        .as_ref()
        .map(|r| (r.title.clone(), r.text.clone()))
        .or_else(|| {
            proposal_rec
                .as_ref()
                .map(|p| (p.title.clone(), p.text.clone()))
        })
        .unwrap_or_default();
    // The version the person read: if the set moves while this is open, the tracker says so
    // instead of committing past it.
    let mut version = use_signal(|| page.version);
    let mut title = use_signal(|| seed.0.clone());
    let mut text = use_signal(|| seed.1.clone());
    let mut rework = use_signal(|| false);
    let mut picks = use_signal(Vec::<String>::new);
    let mut error = use_signal(String::new);
    let mut moved = use_signal(|| None::<Moved>);
    let mut busy = use_signal(|| false);
    let scope = dioxus::dioxus_core::current_scope_id();
    use_effect(move || {
        focus(if mode == PanelMode::Accept {
            "decision-text"
        } else {
            "decision-title-field"
        })
    });
    let gone = match mode {
        PanelMode::Supersede => ruling_rec.is_none(),
        PanelMode::Accept | PanelMode::Finish => proposal_rec.is_none(),
        PanelMode::Commit => false,
    };
    let (heading, send) = panel_copy(mode, ruling_rec.as_ref(), proposal_rec.as_ref());
    if gone {
        return rsx! {
            Shell { title: heading, labelled: "decision-title", wide: false,
                p { role: "alert", "That record is no longer on this feature. Nothing was sent." }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Close" }
                }
            }
        };
    }
    let feature = page.id.clone();
    let section = proposal_rec.as_ref().and_then(|p| p.section.clone());
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *busy.peek() {
            return;
        }
        let (t, x) = (title.peek().clone(), text.peek().clone());
        let chosen = rework.peek().then(|| picks.peek().clone());
        let (feature2, section) = (feature.clone(), section.clone());
        let r = match panel_request(
            mode,
            &feature,
            *version.peek(),
            &t,
            &x,
            chosen.as_deref(),
            ruling,
            proposal_rec.as_ref(),
        ) {
            Ok(r) => r,
            Err(why) => {
                let field = if field_problem("title", &t, LIMIT_TITLE).is_some() {
                    "decision-title-field"
                } else if chosen.is_some() && field_problem("text", &x, LIMIT_RULING).is_none() {
                    "decision-rework"
                } else {
                    "decision-text"
                };
                error.set(why);
                focus(field);
                return;
            }
        };
        busy.set(true);
        dioxus::dioxus_core::Runtime::current().in_scope(scope, || {
            spawn(async move {
                let r = app::feature_send(store, r).await;
                busy.set(false);
                match r {
                    Ok(body) => {
                        said.set(panel_said(mode, ruling, proposal));
                        written_in(store, mode, &feature2, proposal, section, &x, &body);
                        close(store);
                    }
                    Err((why, body)) => match moved_rulings(&body) {
                        // Keep what was typed; show what changed above it, and commit against
                        // the new set on the next press.
                        Some(m) => {
                            version.set(m.version);
                            moved.set(Some(m));
                            error.set(String::new());
                        }
                        None => error.set(why),
                    },
                }
            });
        });
    };
    let preview = {
        let (t, x) = (
            title.read().trim().to_string(),
            text.read().trim().to_string(),
        );
        if x.is_empty() {
            String::new()
        } else {
            format!("{t}\n\n{x}")
        }
    };
    let accept = mode == PanelMode::Accept;
    rsx! {
        Shell { title: heading, labelled: "decision-title", described: "decision-undo", wide: true,
            form { class: "feature-dialog-form", novalidate: true, onsubmit: submit,
                if let Some(m) = moved.read().as_ref() {
                    div { class: "moved",
                        p { role: "alert", "Decisions changed while you were writing. Review and commit again." }
                        ul {
                            for r in m.rulings.iter().filter(|r| m.current.contains(&r.n)) {
                                li { key: "{r.n}", strong { "D{r.n}" } " {plain(&r.title)}" }
                            }
                        }
                    }
                }
                div { class: "field",
                    label { class: "field-label", r#for: "decision-title-field", "Title" }
                    input {
                        id: "decision-title-field",
                        r#type: "text",
                        autocomplete: "off",
                        readonly: accept,
                        "aria-readonly": accept.then_some("true"),
                        "aria-required": "true",
                        "aria-describedby": "decision-title-count",
                        value: "{title}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |e| title.set(e.value()),
                    }
                    Counter { id: "decision-title-count", text: title.read().clone(), max: LIMIT_TITLE }
                }
                div { class: "field",
                    label { class: "field-label", r#for: "decision-text",
                        if accept { "Text (edit it to commit your own wording; the proposal keeps its own)" } else { "Text" }
                    }
                    textarea {
                        id: "decision-text",
                        rows: "6",
                        "aria-required": "true",
                        "aria-describedby": "decision-text-count decision-frozen",
                        value: "{text}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |e| text.set(e.value()),
                    }
                    Counter { id: "decision-text-count", text: text.read().clone(), max: LIMIT_RULING }
                }
                match built.as_ref() {
                    None => rsx! { p { class: "note", "Reading which items are built on an older set\u{2026}" } },
                    Some(list) if list.is_empty() => rsx! { p { class: "note", "No built items are waiting on an older set." } },
                    Some(list) => rsx! {
                        fieldset { class: "built",
                            legend { "Built on an older set" }
                            div { class: "radio",
                                input {
                                    r#type: "radio",
                                    name: "rework",
                                    id: "decision-wording",
                                    checked: !*rework.read(),
                                    onchange: move |_| {
                                        rework.set(false);
                                        picks.set(Vec::new());
                                    },
                                }
                                label { r#for: "decision-wording", "Wording only, no rework" }
                            }
                            div { class: "radio",
                                input {
                                    r#type: "radio",
                                    name: "rework",
                                    id: "decision-rework",
                                    checked: *rework.read(),
                                    onchange: move |_| rework.set(true),
                                }
                                label { r#for: "decision-rework", "Rework these:" }
                            }
                            ul { class: "built-list",
                                for i in list.iter() {
                                    li { key: "{i.id}",
                                        input {
                                            r#type: "checkbox",
                                            id: "built-{i.id}",
                                            disabled: !*rework.read(),
                                            checked: picks.read().contains(&i.id),
                                            onchange: {
                                                let id = i.id.clone();
                                                move |e: FormEvent| {
                                                    let mut p = picks.write();
                                                    p.retain(|x| *x != id);
                                                    if e.checked() {
                                                        p.push(id.clone());
                                                    }
                                                }
                                            },
                                        }
                                        label { r#for: "built-{i.id}",
                                            span { class: "mono", "{i.id}" }
                                            " {i.work.replace('_', \" \")} \u{b7} {i.stage.as_deref().unwrap_or(\"unknown\")} "
                                            span { class: "muted", "{plain(&i.title)}" }
                                        }
                                    }
                                }
                            }
                        }
                    },
                }
                section { class: "preview", aria_labelledby: "decision-preview",
                    h3 { class: "sub-title", id: "decision-preview", "Preview" }
                    p { class: "note", id: "decision-frozen", "This text is frozen once committed. It changes only when a later decision supersedes it." }
                    if !preview.is_empty() {
                        pre { class: "frozen", dir: "auto", "{preview}" }
                    }
                }
                p { class: "note", id: "decision-undo", "There is no undo. The only way back is to supersede this decision with a new one." }
                p { class: "field-error", role: "alert", "{error}" }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    Go { label: send.to_string(), busy: *busy.read(), danger: false }
                }
            }
        }
    }
}

/// Publishing a spec commit: the commit or a link to it, the decisions it writes in, and what
/// publishing it would do by the tracker's own publish run on this fold.
#[component]
fn Publish(page: FeaturePage) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let start = use_hook(|| publish_start(&page, &seed_commit()));
    let mut input = use_signal(|| start.0.clone());
    let mut covers = use_signal(|| start.1.clone());
    let mut resplit = use_signal(|| false);
    let ticked = use_signal(|| start.2.clone());
    let from = use_signal(|| start.3.clone());
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let scope = dioxus::dioxus_core::current_scope_id();
    use_effect(|| focus("publish-commit"));
    let commit = commit_from(&input.read());
    let preview = {
        let feature = page.id.clone();
        let chosen = covers.read().clone();
        let resplit = *resplit.read();
        commit
            .as_ref()
            .map(|c| app::publish_preview(store, &feature, c, &chosen, resplit))
    };
    let lines = match &preview {
        None => vec!["Enter the commit to see what publishing it would do.".to_string()],
        Some(None) => vec!["The preview could not run. Publishing still works.".to_string()],
        Some(Some(p)) => preview_lines(p),
    };
    let refused =
        matches!(&preview, Some(Some(p)) if p.refused.is_some() || p.split_refused.is_some());
    let current = page.current.clone();
    let uncovered = page.light.uncovered.clone();
    let help = match page.published.last() {
        Some(c) => format!(
            "A 40-character commit id, or a link to one. The newest is {}.",
            short_commit(&c.commit)
        ),
        None => {
            "A 40-character commit id, or a link to one. The first commit opens the work split."
                .into()
        }
    };
    let read = page.spec_read.clone();
    let feature = page.id.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *busy.peek() {
            return;
        }
        let raw = input.peek().clone();
        let r = match publish_request(&feature, &raw, &covers.peek(), *resplit.peek()) {
            Ok(r) => r,
            Err(why) => {
                error.set(why);
                focus("publish-commit");
                return;
            }
        };
        busy.set(true);
        let commit = commit_from(&raw).unwrap_or_default();
        dioxus::dioxus_core::Runtime::current().in_scope(scope, || {
            spawn(async move {
                let r = app::feature_send(store, r).await;
                busy.set(false);
                match r {
                    Ok(body) => {
                        said.set(published_said(&body, &commit));
                        close(store);
                    }
                    Err((why, _)) => error.set(why),
                }
            });
        });
    };
    rsx! {
        Shell { title: "Publish a spec commit".to_string(), labelled: "publish-title", described: "publish-help", wide: true,
            form { class: "feature-dialog-form", novalidate: true, onsubmit: submit,
                div { class: "field",
                    label { class: "field-label", r#for: "publish-commit", "Commit" }
                    input {
                        id: "publish-commit",
                        class: "mono",
                        r#type: "text",
                        autocomplete: "off",
                        spellcheck: "false",
                        "aria-required": "true",
                        "aria-describedby": "publish-help",
                        "aria-invalid": (!error.read().is_empty()).then_some("true"),
                        value: "{input}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: {
                            let page = page.clone();
                            move |e: FormEvent| {
                            let v = e.value();
                            retick(&page, &v, ticked, covers, from);
                            input.set(v);
                            error.set(String::new());
                        }
                        },
                    }
                    p { class: "note", id: "publish-help", "{help}" }
                    if let Some(r) = read {
                        button {
                            r#type: "button",
                            class: "btn small",
                            onclick: {
                                let (c, page) = (r.commit.clone(), page.clone());
                                move |_| {
                                    retick(&page, &c, ticked, covers, from);
                                    input.set(c.clone());
                                    error.set(String::new());
                                    focus("publish-commit");
                                }
                            },
                            "Use {short_commit(&r.commit)}, the commit ingest last read"
                        }
                        if let Some(line) = read_readiness(&r) {
                            p {
                                class: if r.unproven.is_empty() && r.unshaped.is_empty() { "note" } else { "note margin-unproven" },
                                id: "publish-ready",
                                "{line}"
                            }
                        }
                    }
                }
                if page.rulings.is_empty() {
                    p { class: "note", "No decisions to cover yet." }
                } else {
                    fieldset { class: "built",
                        legend { "Decisions this commit writes in" }
                        ul { class: "built-list",
                            for r in page.rulings.iter() {
                                li { key: "{r.n}",
                                    input {
                                        r#type: "checkbox",
                                        id: "cover-{r.n}",
                                        checked: covers.read().contains(&r.n),
                                        onchange: {
                                            let n = r.n;
                                            move |e: FormEvent| {
                                                let mut c = covers.write();
                                                c.retain(|x| *x != n);
                                                if e.checked() {
                                                    c.push(n);
                                                }
                                            }
                                        },
                                    }
                                    label { r#for: "cover-{r.n}",
                                        strong { "D{r.n}" }
                                        " {plain(&r.title)}"
                                        if !current.contains(&r.n) { " (replaced)" }
                                        if current.contains(&r.n) && !uncovered.contains(&r.n) { " (already in a published commit)" }
                                    }
                                }
                            }
                        }
                        p { class: "note", role: "status", "{from}" }
                        p { class: "note", "This is your statement: the tracker does not read the file." }
                    }
                }
                div { class: "field-check",
                    input {
                        r#type: "checkbox",
                        id: "publish-resplit",
                        checked: *resplit.read(),
                        "aria-describedby": "publish-resplit-help",
                        onchange: move |e: FormEvent| resplit.set(e.checked()),
                    }
                    label { r#for: "publish-resplit", "Split the work again" }
                    p { class: "note", id: "publish-resplit-help", "Opens a new split item for this commit, if the budget pays for it." }
                }
                section { class: "publish-preview", aria_labelledby: "publish-preview-title",
                    h3 { class: "sub-title", id: "publish-preview-title", "What publishing does" }
                    for (i , l) in lines.iter().enumerate() {
                        p {
                            key: "{i}",
                            class: if i == 0 { "preview-line" } else { "note" },
                            "data-tone": (i == 0 && refused).then_some("bad"),
                            "aria-live": (i == 0).then_some("polite"),
                            "{l}"
                        }
                    }
                }
                p { class: "field-error", role: "alert", "{error}" }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    Go { label: "Publish".to_string(), busy: *busy.read(), danger: false }
                }
            }
        }
    }
}

/// The commit typed into the publish box when it opens: none, so it starts on the spec
/// commit ingest read that nothing has published, but `fcommit=SHA` in the built-in log, so a
/// screenshot can show the preview of another.
fn seed_commit() -> String {
    #[cfg(feature = "fixture")]
    {
        app::fixture_param("fcommit").unwrap_or_default()
    }
    #[cfg(not(feature = "fixture"))]
    {
        String::new()
    }
}

/// Ticks the decisions the spec's markers name at the commit typed, when ingest read that
/// commit, and says where the ticks came from. Ticks the person changed stay until the commit
/// does.
fn retick(
    page: &FeaturePage,
    raw: &str,
    mut ticked: Signal<Option<String>>,
    mut covers: Signal<Vec<u32>>,
    mut from: Signal<String>,
) {
    let commit = commit_from(raw);
    let marked = marker_covers(page, commit.as_deref());
    let key = marked.as_ref().and(commit.clone());
    if *ticked.peek() != key {
        ticked.set(key);
        if let Some(m) = marked {
            covers.set(m);
        }
    }
    from.set(ticks_from(page, commit.as_deref()));
}

/// After an Accept opened with "Accept and write it here", hands the new decision to the
/// open spec editor, which writes its text under the proposal's section with its marker.
fn written_in(
    mut store: Store,
    mode: PanelMode,
    feature: &str,
    proposal: Option<u32>,
    section: Option<String>,
    text: &str,
    body: &serde_json::Value,
) {
    let asked = store.write_here.peek().clone();
    let Some(ruling) = body
        .get("ruling")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
    else {
        return;
    };
    if mode == PanelMode::Accept
        && proposal.is_some()
        && asked == proposal.map(|p| (feature.to_string(), p))
    {
        store.written.set(Some(app::Written {
            feature: feature.to_string(),
            ruling,
            section,
            text: text.trim().to_string(),
        }));
    }
}

/// A reason, up to 1 KiB, for rejecting a proposal or closing or reopening the feature.
#[component]
fn Reason(page: FeaturePage, kind: ReasonKind, proposal: Option<u32>) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let c = reason_copy(kind, &page.name(), proposal);
    let mut reason = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let scope = dioxus::dioxus_core::current_scope_id();
    use_effect(|| focus("reason-text"));
    let gone = kind == ReasonKind::Reject
        && !page
            .proposals
            .iter()
            .any(|p| Some(p.p) == proposal && p.is_open());
    if gone {
        return rsx! {
            Shell { title: c.title.clone(), labelled: "reason-title", wide: false,
                p { role: "alert", "Someone already accepted or rejected that proposal. Nothing was sent." }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Close" }
                }
            }
        };
    }
    let feature = page.id.clone();
    let done = c.said.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *busy.peek() {
            return;
        }
        let text = reason.peek().clone();
        if let Some(why) = field_problem("reason", &text, LIMIT_REASON) {
            error.set(why);
            focus("reason-text");
            return;
        }
        let r = match kind {
            ReasonKind::Reject => reject_request(&feature, proposal.unwrap_or_default(), &text),
            k => close_request(&feature, k == ReasonKind::Reopen, &text),
        };
        busy.set(true);
        let done = done.clone();
        dioxus::dioxus_core::Runtime::current().in_scope(scope, || {
            spawn(async move {
                let r = app::feature_send(store, r).await;
                busy.set(false);
                match r {
                    Ok(_) => {
                        said.set(done);
                        close(store);
                    }
                    Err((why, _)) => error.set(why),
                }
            });
        });
    };
    rsx! {
        Shell { title: c.title.clone(), labelled: "reason-title", described: "reason-does", wide: false,
            form { class: "feature-dialog-form", novalidate: true, onsubmit: submit,
                p { id: "reason-does", "{c.does}" }
                div { class: "field",
                    label { class: "field-label", r#for: "reason-text", "{c.label}" }
                    textarea {
                        id: "reason-text",
                        rows: "4",
                        "aria-required": "true",
                        "aria-describedby": "reason-count",
                        "aria-invalid": (!error.read().is_empty()).then_some("true"),
                        value: "{reason}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |e| reason.set(e.value()),
                    }
                    Counter { id: "reason-count", text: reason.read().clone(), max: LIMIT_REASON }
                }
                p { class: "field-error", role: "alert", "{error}" }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    Go { label: c.send.to_string(), busy: *busy.read(), danger: c.danger }
                }
            }
        }
    }
}
