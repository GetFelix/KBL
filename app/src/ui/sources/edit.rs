//! Editing on the Sources page: a source's rules, a template's rules, and adding sources. The
//! rules editor is the TypeScript page's: rules from a template with overrides, or rules of the
//! source's own as a form or as JSON, checked by core on each edit.

use std::collections::BTreeSet;

use dioxus::prelude::*;
use serde_json::{Map, Value, json};

use super::{Dry, DryResult, Page, fixture};
use crate::app::{self, Store};
use crate::logic::admission::Waiting;
use crate::logic::first_import::{Import, effective_of, offer_text, propose_to_admit, start_rules};
use crate::logic::signin::encode_component;
use crate::logic::sources::{
    MAX_CONNECT, RuleChoice, SourceDetail, Template, Vendor, choice_body, key_problem,
    refusal_message,
};
use crate::logic::sources_form::{
    Editor, Field, ForSource, fields_for, source_problem, typed_sources,
};
use crate::tracker::Outcome;
use crate::ui::palette::typing;

/// The name the rule picker shows for rule `i`.
fn rule_name(rule: &Map<String, Value>, i: usize) -> String {
    rule.get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map_or_else(|| format!("rule {}", i + 1), str::to_string)
}

/// Whether the tracker refused rules as rules, rather than the call.
fn bad_rules(o: &Outcome) -> bool {
    matches!(o, Outcome::Refused { why, .. } if why == "bad_rules")
}

/// The editor itself: where the rules come from, the form or the JSON, then what core says.
/// `on` is None for a template, which names no vendor or repository.
#[component]
fn RulesEditor(editor: Signal<Editor>, on: Option<ForSource>, templates: Vec<Template>) -> Element {
    let store: Store = use_context();
    let e = editor.read().clone();
    let verdict = e.verdict(on.as_ref(), &templates);
    let fields = fields_for(on.as_ref().map(|o| o.vendor));
    let has_templates = !templates.is_empty();
    let invalid = if verdict.error.is_empty() {
        "false"
    } else {
        "true"
    };
    let ok_text = if on.is_some() {
        "The rules check out."
    } else {
        "The template checks out; each source that uses it is checked too."
    };
    rsx! {
        div { class: "src-editor",
            if on.is_some() {
                fieldset { class: "src-choice",
                    legend { class: "field-label", "Rules from" }
                    label { class: "src-radio",
                        input {
                            r#type: "radio",
                            name: "src-rules-from",
                            checked: e.from_template,
                            disabled: !has_templates,
                            onchange: move |_| editor.write().from_template = true,
                        }
                        if has_templates { " A template, with overrides" } else { " A template (none yet)" }
                    }
                    label { class: "src-radio",
                        input {
                            r#type: "radio",
                            name: "src-rules-from",
                            checked: !e.from_template,
                            onchange: move |_| editor.write().from_template = false,
                        }
                        " Rules of its own"
                    }
                }
            }
            if e.from_template {
                div { class: "src-panel",
                    label { class: "field",
                        span { class: "field-label", "Template" }
                        select {
                            class: "field-select",
                            "data-template-pick": "",
                            onchange: move |ev| editor.write().template = ev.value(),
                            for t in templates.iter() {
                                option { key: "{t.name}", value: "{t.name}", selected: t.name == e.template, "{t.name}" }
                            }
                        }
                        span { class: "hint", "Its rules, each with this source's repository." }
                    }
                    label { class: "field",
                        span { class: "field-label", "Overrides" }
                        textarea {
                            class: "src-area mono",
                            rows: "4",
                            placeholder: "{{ \"labels_any\": [\"bug\"], \"cap\": 5 }}",
                            aria_invalid: invalid,
                            aria_describedby: "src-rules-verdict",
                            value: "{e.overrides}",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |ev| editor.write().overrides = ev.value(),
                        }
                        span { class: "hint", "A JSON object of fields set on each of the template's rules. Not name or repo." }
                    }
                }
            } else {
                div { class: "chips src-tabs", role: "tablist", aria_label: "Rules as",
                    button {
                        class: "chip",
                        r#type: "button",
                        role: "tab",
                        "data-on": if !e.json { Some("") } else { None },
                        aria_selected: if e.json { "false" } else { "true" },
                        onclick: move |_| {
                            editor.write().show_form();
                        },
                        "Form"
                    }
                    button {
                        class: "chip",
                        r#type: "button",
                        role: "tab",
                        "data-on": if e.json { Some("") } else { None },
                        aria_selected: if e.json { "true" } else { "false" },
                        onclick: move |_| editor.write().show_json(),
                        "JSON"
                    }
                }
                if e.json {
                    div { class: "src-panel", role: "tabpanel",
                        textarea {
                            class: "src-area src-json mono",
                            rows: "14",
                            aria_label: "Rules as JSON",
                            aria_invalid: invalid,
                            aria_describedby: "src-rules-verdict",
                            value: "{e.json_text}",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |ev| editor.write().set_json(ev.value()),
                        }
                    }
                } else {
                    div { class: "src-panel", role: "tabpanel",
                        div { class: "src-rule-pick",
                            label { class: "field",
                                span { class: "field-label", "Rule" }
                                select {
                                    class: "field-select",
                                    "data-rule-pick": "",
                                    onchange: move |ev| {
                                        if let Ok(i) = ev.value().parse() {
                                            editor.write().select(i);
                                        }
                                    },
                                    for (i, r) in e.rules.iter().enumerate() {
                                        option { key: "{i}", value: "{i}", selected: i == e.at, "{rule_name(r, i)}" }
                                    }
                                }
                            }
                            button { class: "btn small", r#type: "button", onclick: move |_| editor.write().add_rule(), "Add rule" }
                            if e.rules.len() > 1 {
                                button { class: "btn small ghost src-remove", r#type: "button", onclick: move |_| editor.write().delete_rule(), "Delete rule" }
                            }
                        }
                        div { class: "src-form",
                            for f in fields {
                                RuleField { key: "{f.key()}", editor, field: f, value: e.form.get(&f).cloned().unwrap_or_default() }
                            }
                        }
                    }
                }
            }
            div { class: "src-verdict", id: "src-rules-verdict", role: "status", aria_live: "polite", "data-rules-ok": verdict.error.is_empty(),
                if verdict.error.is_empty() {
                    p { class: "src-ok", "{ok_text}" }
                } else {
                    p { class: "field-error", "{verdict.error}" }
                }
                if !verdict.findings.is_empty() {
                    ul { class: "src-findings",
                        for (n, f) in verdict.findings.iter().enumerate() {
                            li { key: "{n}", "data-level": f.level.key(), "{f.scope}: {f.message}" }
                        }
                    }
                }
            }
        }
    }
}

/// One field of the rules form.
#[component]
fn RuleField(editor: Signal<Editor>, field: Field, value: String) -> Element {
    let store: Store = use_context();
    let f = field;
    let set = move |ev: Event<FormData>| editor.write().set_field(f, ev.value());
    let control = match f {
        Field::Mode => rsx! {
            select { class: "field-select", "data-field": f.key(), onchange: set,
                if value.is_empty() {
                    option { value: "", selected: true, "Choose..." }
                }
                option { value: "propose", selected: value == "propose", "Review imports myself" }
                option { value: "admit", selected: value == "admit", "Let agents triage" }
            }
        },
        Field::Triage => rsx! {
            select { class: "field-select", "data-field": f.key(), onchange: set,
                option { value: "run", selected: value != "skip", "Triage first" }
                option { value: "skip", selected: value == "skip", "Advanced: skip triage (with Let agents triage only)" }
            }
        },
        _ if f.multiline() => rsx! {
            textarea {
                class: "src-area",
                rows: "3",
                "data-field": f.key(),
                value: "{value}",
                onfocus: move |_| typing(store, true),
                onblur: move |_| typing(store, false),
                oninput: set,
            }
        },
        _ => rsx! {
            input {
                "data-field": f.key(),
                inputmode: if f.numeric() { "numeric" } else { "text" },
                autocomplete: "off",
                value: "{value}",
                onfocus: move |_| typing(store, true),
                onblur: move |_| typing(store, false),
                oninput: set,
            }
        },
    };
    rsx! {
        label { class: "field",
            span { class: "field-label", "{f.label()}" }
            {control}
            if !f.hint().is_empty() {
                span { class: "hint", "{f.hint()}" }
            }
        }
    }
}

/// The open source's rules, being edited. Saving checks with the tracker; a dry run tries the
/// rules as they stand without saving them.
#[component]
pub(super) fn RulesPane(page: Page, detail: SourceDetail, now: f64) -> Element {
    let store: Store = use_context();
    let templates = page.lists.read().templates.clone();
    let editor = use_signal(|| Editor::new(&detail.choice, &templates, true));
    let mut error = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let d = detail;
    let on = ForSource {
        vendor: d.row.vendor,
        source: d.row.source.clone(),
        write: d.row.write,
    };
    let ok = editor
        .read()
        .verdict(Some(&on), &templates)
        .error
        .is_empty();
    let busy = *saving.read() || *page.dry.read() == Dry::Asking;
    let source = d.row.source.clone();
    let (dry_src, save_src) = (source.clone(), source.clone());
    let paused = d.row.paused;
    // After a save that turns a proposing rule into an admitting one: the issues already waiting
    // in Triage, and what queuing triage for them did.
    let mut offer = use_signal(|| None::<Waiting>);
    let mut offer_line = use_signal(String::new);
    let mut queueing = use_signal(|| false);
    let old_rules = d
        .effective
        .clone()
        .unwrap_or_else(|| effective_of(&d.choice, &templates));
    let save_templates = templates.clone();
    let save = move |_| {
        let Ok(c) = editor.peek().choice() else {
            return;
        };
        let src = save_src.clone();
        let old_rules = old_rules.clone();
        let new_rules = effective_of(&c, &save_templates);
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            let (o, _) = app::sources_call(
                store,
                "PUT",
                format!("sources/{}/rules", encode_component(&src)),
                Some(choice_body(&c)),
            )
            .await;
            saving.set(false);
            if matches!(o, Outcome::Ok { .. }) {
                let mut page = page;
                let still = if paused { "; it is still paused" } else { "" };
                page.status.set(format!("Saved the rules of {src}{still}."));
                page.load(store, false);
                // Changing the mode re-reads nothing: issues imported under `propose` wait.
                if propose_to_admit(&old_rules, &new_rules)
                    && let Ok(w) = app::admission_preview_in(store, Some(src.clone())).await
                    && w.waiting > 0
                {
                    offer.set(Some(w));
                    return;
                }
                page.open(store, src);
            } else if bad_rules(&o) {
                error.set(format!(
                    "The tracker refused the rules: {}",
                    refusal_message(&o)
                ));
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let offered = offer.read().clone();
    let queue_src = source.clone();
    let done_src = source.clone();
    rsx! {
        section { class: "surface span-5 src-side", aria_labelledby: "src-side-title", "data-rules": "{source}",
            div { class: "row head",
                p { class: "title", id: "src-side-title", "Rules of " span { class: "mono", "{source}" } }
            }
            RulesEditor { editor, on: Some(on), templates }
            if !error.read().is_empty() {
                p { class: "field-error", role: "alert", "{error}" }
            }
            div { class: "src-offer-live", role: "status", aria_live: "polite",
                if let Some(w) = offered.clone() {
                    div { class: "src-offer", "data-backfill-offer": "{w.waiting}",
                        p { "{offer_text(w.waiting)}" }
                        p { class: "note", "They wait in Triage with no agent work. Queuing gives each a triage and an augment item for agents; your decision still accepts the issue." }
                        if offer_line.read().is_empty() {
                            div { class: "btns",
                                button {
                                    class: "btn small primary",
                                    r#type: "button",
                                    "data-backfill-queue": "",
                                    disabled: *queueing.read(),
                                    onclick: move |_| {
                                        if *queueing.peek() {
                                            return;
                                        }
                                        queueing.set(true);
                                        let ids: Vec<String> = w.items.iter().map(|(i, _)| i.clone()).collect();
                                        let project = queue_src.clone();
                                        spawn(async move {
                                            let line = match app::admission_backfill_in(store, Some(project), ids).await {
                                                Ok(b) => crate::logic::admission::bulk_line(&b, 0, &[]),
                                                Err(why) => why,
                                            };
                                            queueing.set(false);
                                            offer_line.set(line);
                                        });
                                    },
                                    "Queue triage for {w.waiting}"
                                }
                                button {
                                    class: "btn small ghost",
                                    r#type: "button",
                                    onclick: move |_| offer.set(None),
                                    "Not now"
                                }
                            }
                        } else {
                            p { "{offer_line}" }
                        }
                    }
                }
            }
            div { class: "btns",
                button {
                    class: "btn small",
                    r#type: "button",
                    "data-dry-run": "",
                    disabled: !ok || busy,
                    onclick: move |_| {
                        if let Ok(c) = editor.peek().choice() {
                            page.dry_run(store, dry_src.clone(), Some(c));
                        }
                    },
                    "Dry run"
                }
                span { class: "src-spacer" }
                if offered.is_some() {
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        onclick: move |_| {
                            page.open(store, done_src.clone());
                        },
                        "Done"
                    }
                } else {
                    button { class: "btn small ghost", r#type: "button", onclick: move |_| page.edit(false), "Cancel" }
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        "data-save-rules": "",
                        disabled: !ok || busy,
                        onclick: save,
                        "Save rules"
                    }
                }
            }
            DryResult { page, source: source.clone(), now }
        }
    }
}

/// A template being edited or made. A new one is named first; a template's name does not change.
#[component]
pub(super) fn TemplatePane(
    page: Page,
    template: Template,
    new: bool,
    editing: Signal<Option<(Template, bool)>>,
) -> Element {
    let store: Store = use_context();
    let templates = page.lists.read().templates.clone();
    let editor = use_signal(|| {
        let start = RuleChoice {
            rules: template.rules.clone(),
            ..RuleChoice::default()
        };
        Editor::new(&start, &templates, false)
    });
    let mut name = use_signal(|| template.name.clone());
    let mut error = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let ok = editor.read().verdict(None, &templates).error.is_empty();
    let save = move |_| {
        let n = name.peek().trim().to_string();
        let why = key_problem(&n);
        if !why.is_empty() {
            error.set(format!("Name: {why}"));
            return;
        }
        let Ok(c) = editor.peek().choice() else {
            return;
        };
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            let (o, _) = app::sources_call(
                store,
                "PUT",
                format!("rule-templates/{}", encode_component(&n)),
                Some(json!({ "rules": c.rules })),
            )
            .await;
            saving.set(false);
            if matches!(o, Outcome::Ok { .. }) {
                let mut page = page;
                page.status.set(format!(
                    "Saved the template {n}. Sources that use it read it from their next config poll."
                ));
                page.load(store, false);
                editing.set(None);
            } else if bad_rules(&o) {
                error.set(format!(
                    "The tracker refused the rules: {}",
                    refusal_message(&o)
                ));
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let title = if new {
        "New template".to_string()
    } else {
        format!("Template {}", template.name)
    };
    rsx! {
        section { class: "surface span-5 src-side", aria_labelledby: "src-tpl-side-title", "data-template-edit": "{template.name}",
            div { class: "row head",
                p { class: "title", id: "src-tpl-side-title", "{title}" }
            }
            if new {
                label { class: "field",
                    span { class: "field-label", "Name" }
                    input {
                        class: "mono",
                        id: "src-template-name",
                        autocomplete: "off",
                        value: "{name}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |ev| name.set(ev.value()),
                    }
                    span { class: "hint", "Letters, digits, - and _." }
                }
            }
            p { class: "note", "A template names no repository: each source that uses it adds its own." }
            RulesEditor { editor, on: None, templates }
            if !error.read().is_empty() {
                p { class: "field-error", role: "alert", "{error}" }
            }
            div { class: "btns",
                span { class: "src-spacer" }
                button { class: "btn small ghost", r#type: "button", onclick: move |_| editing.set(None), "Cancel" }
                button {
                    class: "btn small primary",
                    r#type: "button",
                    "data-save-template": "",
                    disabled: !ok || *saving.read(),
                    onclick: save,
                    "Save template"
                }
            }
        }
    }
}

/// Adding sources through one connection, saved paused. Each typed id or link is read as the
/// connection's vendor reads it; what cannot be read is listed. A source already added has its
/// rules replaced. With Resume ticked, each one is resumed once a dry run of it passes.
#[component]
pub(super) fn AddSources(page: Page) -> Element {
    let store: Store = use_context();
    let lists = page.lists.read().clone();
    let mut conn = use_signal(|| {
        lists
            .connections
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_default()
    });
    // The built-in log's `typed=` fills the box, with %0A between lines.
    let mut typed = use_signal(|| {
        fixture("typed")
            .map(|t| {
                t.replace("%0A", "\n")
                    .replace("%2F", "/")
                    .replace("%3A", ":")
                    .replace("%20", " ")
            })
            .unwrap_or_default()
    });
    // What is not ticked: a newly typed source starts ticked.
    let mut unpicked = use_signal(BTreeSet::<String>::new);
    let mut filter = use_signal(String::new);
    let mut write = use_signal(|| false);
    // What the rules start as: an `Import` key, or `t:NAME` for a template.
    let mut rules_pick = use_signal(|| Import::All.key().to_string());
    let mut label = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut adding = page.adding;
    let mut status = page.status;
    let vendor = lists
        .connections
        .iter()
        .find(|c| c.name == *conn.read())
        .map_or(Vendor::Github, |c| c.vendor);
    let (found, problems) = typed_sources(vendor, &typed.read(), source_problem);
    let picked: Vec<String> = found
        .iter()
        .filter(|id| !unpicked.read().contains(*id))
        .cloned()
        .collect();
    let q = filter.read().trim().to_lowercase();
    let shown: Vec<String> = found
        .iter()
        .filter(|id| id.to_lowercase().contains(&q))
        .cloned()
        .collect();
    let every = !shown.is_empty() && shown.iter().all(|id| !unpicked.read().contains(id));
    let n = picked.len();
    let (go_label, paused_label) = if n > 0 {
        (format!("Add and import {n}"), format!("Add {n}, paused"))
    } else {
        ("Add and import".to_string(), "Add, paused".to_string())
    };
    let pick = rules_pick.read().clone();
    let import = Import::parse(&pick);
    let hint = import.map_or(
        "The template's rules, each with the source's repository.",
        Import::hint,
    );
    let admin = *store.org_admin.read();
    let mut save = {
        let picked = picked.clone();
        move |start: bool| {
            if picked.is_empty() || picked.len() > MAX_CONNECT || *saving.peek() {
                return;
            }
            let chosen = picked.clone();
            let pick = rules_pick.peek().clone();
            let rules = match pick.strip_prefix("t:") {
                Some(t) => RuleChoice {
                    template: Some(t.to_string()),
                    ..RuleChoice::default()
                },
                None => {
                    match start_rules(Import::parse(&pick).unwrap_or_default(), &label.peek()) {
                        Ok(r) => r,
                        Err(why) => {
                            error.set(why.to_string());
                            return;
                        }
                    }
                }
            };
            let level = if *write.peek() { "write" } else { "read" };
            let items: Vec<Value> = chosen
                .iter()
                .map(|s| {
                    let mut m = choice_body(&rules);
                    if let Value::Object(o) = &mut m {
                        o.insert("source".into(), json!(s));
                        o.insert("level".into(), json!(level));
                    }
                    m
                })
                .collect();
            let body = json!({ "connection": *conn.peek(), "sources": items });
            saving.set(true);
            error.set(String::new());
            // In the page's scope: Add sources closes while the resume goes on.
            page.spawn(async move {
                let (o, _) = app::sources_call(store, "POST", "sources".into(), Some(body)).await;
                saving.set(false);
                if !matches!(o, Outcome::Ok { .. }) {
                    error.set(refusal_message(&o));
                    return;
                }
                let k = chosen.len();
                let s = if k == 1 { "" } else { "s" };
                adding.set(false);
                if !start {
                    status.set(format!("Added {k} source{s}, paused. Resume {} to start reading.", if k == 1 { "it" } else { "them" }));
                    page.load(store, false);
                    return;
                }
                // Saved paused; the resume is a second record, so a failure leaves them added
                // and paused, and the line says so.
                let (r, _) = app::sources_call(
                    store,
                    "POST",
                    "sources/resume".into(),
                    Some(json!({ "sources": chosen })),
                )
                .await;
                status.set(if matches!(r, Outcome::Ok { .. }) {
                    format!("Added {k} source{s} and started reading. Their open issues arrive in Triage within a poll.")
                } else {
                    format!("Added {k} source{s}, paused: starting them failed ({}). Resume them from the list.", refusal_message(&r))
                });
                page.load(store, false);
            });
        }
    };
    let mut save_go = save.clone();
    let shown_ids = shown.clone();
    rsx! {
        div { class: "src-add", role: "group", aria_labelledby: "src-add-title", "data-add": "",
            p { class: "title", id: "src-add-title", "Add sources" }
            p { class: "note",
                "Org admins only. Add and import saves the sources and starts reading them at once; Add, paused saves them to check with a dry run first."
                if !admin { " You are not an org admin, so the tracker will refuse this." }
            }
            div { class: "src-add-grid",
                label { class: "field",
                    span { class: "field-label", "Connection" }
                    select {
                        class: "field-select",
                        id: "src-add-conn",
                        onchange: move |ev| conn.set(ev.value()),
                        for c in lists.connections.iter() {
                            option { key: "{c.name}", value: "{c.name}", selected: c.name == *conn.read(), "{c.name} ({c.vendor.label()})" }
                        }
                    }
                }
                label { class: "field",
                    span { class: "field-label", "Access" }
                    select {
                        class: "field-select",
                        id: "src-add-level",
                        onchange: move |ev| write.set(ev.value() == "write"),
                        option { value: "read", selected: !*write.read(), "Read only" }
                        option { value: "write", selected: *write.read(), "Read and write back" }
                    }
                }
                label { class: "field",
                    span { class: "field-label", "What to import" }
                    select {
                        class: "field-select",
                        id: "src-add-template",
                        aria_describedby: "src-add-rules-hint",
                        onchange: move |ev| rules_pick.set(ev.value()),
                        for i in Import::ALL {
                            option { key: "{i.key()}", value: i.key(), selected: pick == i.key(), "{i.text()}" }
                        }
                        for t in lists.templates.iter() {
                            option { key: "{t.name}", value: "t:{t.name}", selected: pick == format!("t:{}", t.name), "Template: {t.name}" }
                        }
                    }
                }
            }
            p { class: "hint src-add-hint", id: "src-add-rules-hint", "{hint}" }
            if import == Some(Import::Label) {
                label { class: "field",
                    span { class: "field-label", "Label" }
                    input {
                        class: "mono",
                        id: "src-add-label",
                        autocomplete: "off",
                        placeholder: "bug",
                        value: "{label}",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |ev| label.set(ev.value()),
                    }
                    span { class: "hint", "One or more, separated by commas. An issue with any of them is imported." }
                }
            }
            label { class: "field",
                span { class: "field-label", "Repositories or projects" }
                textarea {
                    class: "src-area mono",
                    id: "src-add-typed",
                    rows: "4",
                    placeholder: "owner/name\nowner/other",
                    aria_describedby: "src-add-hint",
                    value: "{typed}",
                    onfocus: move |_| typing(store, true),
                    onblur: move |_| typing(store, false),
                    oninput: move |ev| typed.set(ev.value()),
                }
                span { class: "hint", id: "src-add-hint", "One per line or comma separated: {vendor.hint()}." }
            }
            if !problems.is_empty() {
                ul { class: "field-error src-add-problems",
                    for (i, p) in problems.iter().enumerate() {
                        li { key: "{i}", "{p}" }
                    }
                }
            }
            if !found.is_empty() {
                div { class: "src-add-pick",
                    label { class: "src-radio",
                        input {
                            r#type: "checkbox",
                            id: "src-add-all",
                            checked: every,
                            onchange: move |_| {
                                let mut u = unpicked.write();
                                for id in &shown_ids {
                                    if every {
                                        u.insert(id.clone());
                                    } else {
                                        u.remove(id);
                                    }
                                }
                            },
                        }
                        " Select all"
                    }
                    if found.len() > 8 {
                        input {
                            class: "src-add-filter",
                            r#type: "search",
                            placeholder: "Filter the list",
                            aria_label: "Filter the sources to add",
                            value: "{filter}",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |ev| filter.set(ev.value()),
                        }
                    }
                }
                ul { class: "src-add-list", aria_label: "Sources to add",
                    for id in shown.iter() {
                        {
                            let known = lists.rows.iter().any(|r| r.source.eq_ignore_ascii_case(id));
                            let on = !unpicked.read().contains(id);
                            let pick = id.clone();
                            rsx! {
                                li { key: "{id}",
                                    label {
                                        input {
                                            r#type: "checkbox",
                                            checked: on,
                                            onchange: move |_| {
                                                let mut u = unpicked.write();
                                                if !u.remove(&pick) {
                                                    u.insert(pick.clone());
                                                }
                                            },
                                        }
                                        " "
                                        span { class: "mono", "{id}" }
                                        if known {
                                            span { class: "note", " (already connected: its rules are replaced)" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if n > MAX_CONNECT {
                p { class: "field-error", "At most {MAX_CONNECT} at a time." }
            }
            if !error.read().is_empty() {
                p { class: "field-error", role: "alert", "{error}" }
            }
            div { class: "btns",
                span { class: "src-spacer" }
                button { class: "btn small ghost", r#type: "button", onclick: move |_| adding.set(false), "Cancel" }
                button {
                    class: "btn small",
                    r#type: "button",
                    "data-add-paused": "",
                    disabled: n == 0 || n > MAX_CONNECT || *saving.read(),
                    onclick: move |_| save(false),
                    "{paused_label}"
                }
                button {
                    class: "btn small primary",
                    r#type: "button",
                    "data-add-save": "",
                    disabled: n == 0 || n > MAX_CONNECT || *saving.read(),
                    onclick: move |_| save_go(true),
                    "{go_label}"
                }
            }
        }
    }
}
