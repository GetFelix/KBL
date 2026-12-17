//! The API form and preview (docs/design/spec-editor.md#structured-forms), a port of
//! `api-form-view.ts` and `api-preview.ts`.
//!
//! The form has labelled controls for each path of an OpenAPI file, its operations, their
//! parameters, request body and responses, and the schema each carries, inline or a reference
//! to a model. As in the model form, a committed control asks the core for one replacement of
//! the text, which is typed into the text box, and the form is drawn again from the new text.
//! Servers, security and webhooks are shown and kept, not edited. The preview lists the
//! endpoints with the models each accepts and returns, the rels the fold will derive once the
//! text is merged, and the files it names that are not linked, each with Link it.

use dioxus::prelude::*;

use crate::logic::api_form::{
    ApiEdit, ApiForm, ApiPreview, Body, LOCATIONS, METHODS, Media, Named, Operation, Param,
    PathForm, Response, Schema, api_edit, api_path_problem, media_pointer, media_problem,
    param_problem, path_pointer, rel_lines, required_edit, schema_choices, schema_edit,
    schema_value, schema_words, split_key, status_problem, text_edit,
};
use crate::logic::feature_docs::{DocRow, path_problem};
use crate::logic::features::Control;

use super::feature_dialogs::Said;
use super::model_form::{
    Check, Choice, FormHistory, TextBox, control_id, focus_later, form_note, type_and_focus,
};

type Apply = Callback<(ApiEdit, String)>;
type Choices = Vec<(String, String)>;

fn id(parts: &[&str]) -> String {
    control_id(&parts.join("|"))
}

#[component]
pub(super) fn ApiFormView(
    doc: DocRow,
    docs: Vec<DocRow>,
    text: String,
    edit: Control,
    read: Result<ApiForm, String>,
) -> Element {
    let Said(mut said) = use_context();
    let path = doc.path.clone();
    let (t, ed) = (text.clone(), edit.clone());
    let apply = use_callback(move |(e, focus): (ApiEdit, String)| {
        if !ed.enabled {
            said.set(ed.reason.clone());
            return;
        }
        match api_edit(&path, &t, &e) {
            Ok(r) => type_and_focus(r.start, r.end, &r.text, &focus),
            Err(why) => {
                said.set(why);
                focus_later(&focus);
            }
        }
    });
    let note = form_note(&read, &edit);
    rsx! {
        div { class: "model-form api-form", id: "model-form", role: "region", aria_label: "Form",
            FormHistory { edit: edit.clone() }
            p { class: "note", "{note}" }
            if let Ok(f) = &read {
                {
                    let choices = schema_choices(&doc, f, &docs);
                    let all: Vec<String> = f.paths.iter().map(|p| p.path.clone()).collect();
                    rsx! {
                        fieldset { class: "model-form-body", disabled: !edit.enabled,
                            legend { class: "sr-only", "Paths" }
                            p { class: "af-about", "{f.about()}" }
                            if let Some(lock) = &f.lock {
                                p { class: "note", "The form leaves the paths to Text mode. {lock}" }
                            } else {
                                for p in f.paths.iter() {
                                    {rsx! { PathSection { key: "{p.pointer}", path: p.clone(), all: all.clone(), choices: choices.clone(), apply } }}
                                }
                                section { class: "mf-schema", aria_label: "New path",
                                    h4 { "New path" }
                                    AddOperation { path: None, taken: Vec::new(), all: all.clone(), whose: "a new path", apply }
                                }
                            }
                            for s in f.shown.iter() {
                                section { key: "{s.key}", class: "mf-schema af-shown", aria_label: "{s.key}",
                                    h4 { "{s.key}" }
                                    p { class: "note", "Shown and kept as written. Change it in Text mode." }
                                    ul { class: "plain-list",
                                        for (i, l) in s.lines.iter().enumerate() {
                                            li { key: "{i}", "{l}" }
                                        }
                                    }
                                    if s.more > 0 {
                                        p { class: "note", "And {s.more} more." }
                                    }
                                }
                            }
                            if !f.kept.is_empty() {
                                p { class: "note", "Also has {f.kept.join(\", \")}. Change those in Text mode." }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A label with the value as written and why the form leaves it to Text mode.
#[component]
fn Locked(label: String, value: String, lock: String) -> Element {
    let shown = if value.is_empty() {
        String::new()
    } else {
        format!("{value}. ")
    };
    rsx! {
        div { class: "mf-control",
            span { class: "af-label", "{label}" }
            p { class: "note", "{shown}Change it in Text mode. {lock}" }
        }
    }
}

/// A text box and a button that adds what the box names; Enter in the box adds too. `on_add`
/// answers whether it took the name, and the box empties when it did.
#[component]
fn Adder(
    id: String,
    label: String,
    button: String,
    start: String,
    extra: Option<Element>,
    on_add: Callback<String, bool>,
) -> Element {
    let s2 = start.clone();
    let mut value = use_signal(move || s2);
    let run = use_callback(move |()| {
        let v = value.peek().trim().to_string();
        if on_add.call(v) {
            value.set(start.clone());
        }
    });
    rsx! {
        div { class: "mf-add", role: "group", aria_label: "{button}",
            div { class: "mf-control",
                label { r#for: "{id}", "{label}" }
                input {
                    id: "{id}",
                    r#type: "text",
                    autocomplete: "off",
                    spellcheck: "false",
                    value: "{value}",
                    oninput: move |e| value.set(e.value()),
                    onkeydown: move |e: KeyboardEvent| {
                        if e.key() == Key::Enter {
                            e.prevent_default();
                            run.call(());
                        }
                    },
                }
            }
            if let Some(x) = extra {
                {x}
            }
            button { class: "btn small", r#type: "button", onclick: move |_| run.call(()), "{button}" }
        }
    }
}

/// The schema control: a type written here, a schema of this file, or a linked model.
#[component]
fn SchemaControl(
    label: String,
    schema: Option<Schema>,
    pointer: String,
    key_id: String,
    choices: Choices,
    apply: Apply,
) -> Element {
    let s = schema;
    let words = schema_words(s.as_ref());
    if let Some(lock) = s.as_ref().and_then(|s| s.lock.clone()) {
        return rsx! { Locked { label, value: words, lock } };
    }
    if let Some(tl) = s.as_ref().and_then(|s| s.type_lock.clone()) {
        return rsx! {
            div { class: "mf-control",
                span { class: "af-label", "{label}" }
                p { class: "note", "{words}. {tl}" }
            }
        };
    }
    let now = schema_value(s.as_ref());
    let replace_lock = s.as_ref().and_then(|s| s.replace_lock.clone());
    // A schema with fields of its own keeps them: only its type is offered, and the reason says why.
    let mut opts: Choices = vec![(String::new(), "None".into())];
    opts.extend(
        choices
            .into_iter()
            .filter(|(v, _)| replace_lock.is_none() || v.starts_with("type:")),
    );
    if !now.is_empty() && !opts.iter().any(|(v, _)| *v == now) {
        let shown = now
            .trim_start_matches("ref:")
            .trim_start_matches("type:")
            .to_string();
        opts.push((now.clone(), format!("{shown}, as written")));
    }
    let extra = match (&replace_lock, s.as_ref().and_then(|s| s.kind.as_deref())) {
        (Some(r), _) => Some(format!("{words}. {r}")),
        (None, Some("array")) => Some(format!(
            "Each item: {}. Change that in Text mode.",
            words.trim_start_matches("list of ")
        )),
        _ => None,
    };
    let k = key_id.clone();
    rsx! {
        div { class: "mf-control",
            Choice {
                id: key_id.clone(),
                label,
                value: now,
                options: opts,
                on_commit: move |v: String| {
                    if let Some(e) = schema_edit(s.as_ref(), &pointer, &v) {
                        apply.call((e, k.clone()));
                    }
                },
            }
            if let Some(x) = extra {
                p { class: "note", "{x}" }
            }
        }
    }
}

#[component]
fn ParamView(p: Param, list: Vec<Param>, choices: Choices, back: String, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let k = |what: &str| id(&["param", &p.pointer, what]);
    let place = p.place.clone().unwrap_or_else(|| "?".into());
    let title = match (&p.name, &p.reference) {
        (Some(n), _) => format!("{n}, in the {place}"),
        (None, Some(r)) => r.clone(),
        _ => "Parameter".into(),
    };
    let named = p.name.clone().or(p.reference.clone()).unwrap_or_default();
    let (ptr, b2) = (p.pointer.clone(), back.clone());
    let remove_id = k("remove");
    let remove = rsx! {
        button {
            class: "btn small ghost",
            r#type: "button",
            id: "{remove_id}",
            aria_label: "Remove the parameter {named}",
            onclick: move |_| apply.call((ApiEdit::Remove { pointer: ptr.clone() }, b2.clone())),
            "Remove"
        }
    };
    let legend = rsx! {
        legend {
            "{title}"
            if p.required {
                span { class: "mf-required", " required" }
            }
        }
    };
    if let Some(lock) = &p.lock {
        return rsx! {
            fieldset { class: "mf-field", {legend}
                p { class: "note", "The form leaves this parameter to Text mode. {lock}" }
            }
        };
    }
    if let Some(r) = &p.reference {
        return rsx! {
            fieldset { class: "mf-field", {legend}
                p { class: "note", "Defined at {r}. Change it there, or in Text mode." }
                {remove}
            }
        };
    }
    let locked = |key: &str| p.locked.get(key).cloned();
    let (p1, l1, n_id) = (p.clone(), list.clone(), k("name"));
    let n2 = n_id.clone();
    let (p2, in_id) = (p.clone(), k("in"));
    let i2 = in_id.clone();
    let (p3, req_id) = (p.clone(), k("required"));
    let r2 = req_id.clone();
    let (p4, d_id) = (p.clone(), k("description"));
    let d2 = d_id.clone();
    let locations: Choices = LOCATIONS
        .iter()
        .map(|l| (l.to_string(), l.to_string()))
        .collect();
    rsx! {
        fieldset { class: "mf-field", {legend}
            div { class: "mf-grid",
                if let Some(l) = locked("name") {
                    Locked { label: "Name", value: p.name.clone().unwrap_or_default(), lock: l }
                } else {
                    TextBox {
                        id: n_id.clone(),
                        label: "Name",
                        value: p.name.clone().unwrap_or_default(),
                        hint: None,
                        on_commit: move |v: String| {
                            let v = v.trim().to_string();
                            if v == p1.name.clone().unwrap_or_default() {
                                return;
                            }
                            let why = param_problem(&v, p1.place.as_deref().unwrap_or_default(), &l1);
                            if !why.is_empty() {
                                said.set(why);
                                return;
                            }
                            apply.call((ApiEdit::Set { pointer: format!("{}/name", p1.pointer), value: v.into() }, n2.clone()));
                        },
                    }
                }
                if let Some(l) = locked("in") {
                    Locked { label: "Where", value: p.place.clone().unwrap_or_default(), lock: l }
                } else {
                    Choice {
                        id: in_id.clone(),
                        label: "Where",
                        value: p.place.clone().unwrap_or_default(),
                        options: locations,
                        on_commit: move |v: String| {
                            apply.call((ApiEdit::Set { pointer: format!("{}/in", p2.pointer), value: v.into() }, i2.clone()))
                        },
                    }
                }
                if let Some(l) = locked("required") {
                    Locked { label: "Required", value: p.required.to_string(), lock: l }
                } else {
                    Check {
                        id: req_id.clone(),
                        label: "Required",
                        on: p.required,
                        on_commit: move |on: bool| apply.call((required_edit(&p3.pointer, on), r2.clone())),
                    }
                }
                if let Some(l) = locked("description") {
                    Locked { label: "Description", value: p.description.clone().unwrap_or_default(), lock: l }
                } else {
                    TextBox {
                        id: d_id.clone(),
                        label: "Description",
                        value: p.description.clone().unwrap_or_default(),
                        hint: None,
                        on_commit: move |v: String| {
                            if let Some(e) = text_edit(&format!("{}/description", p4.pointer), p4.description.as_deref(), &v, false) {
                                apply.call((e, d2.clone()));
                            }
                        },
                    }
                }
                SchemaControl {
                    label: "Schema",
                    schema: p.schema.clone(),
                    pointer: format!("{}/schema", p.pointer),
                    key_id: k("schema"),
                    choices,
                    apply,
                }
            }
            if !p.kept.is_empty() {
                p { class: "note", "Also has {p.kept.join(\", \")}. Change those in Text mode." }
            }
            {remove}
        }
    }
}

#[component]
fn Params(at: String, list: Vec<Param>, choices: Choices, whose: String, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let mut place = use_signal(|| "query".to_string());
    let add_id = id(&["add-param", &at]);
    let where_id = id(&["add-param-in", &at]);
    let (l2, a2, f2) = (list.clone(), at.clone(), add_id.clone());
    let on_add = use_callback(move |v: String| {
        let w = place.peek().clone();
        let why = param_problem(&v, &w, &l2);
        if !why.is_empty() {
            said.set(why);
            focus_later(&f2);
            return false;
        }
        let to = id(&["param", &format!("{a2}/parameters/{}", l2.len()), "name"]);
        apply.call((
            ApiEdit::AddParameter {
                at: a2.clone(),
                name: v,
                place: w,
            },
            to,
        ));
        true
    });
    let extra = rsx! {
        div { class: "mf-control",
            label { r#for: "{where_id}", "Where" }
            select { id: "{where_id}", onchange: move |e| place.set(e.value()),
                for l in LOCATIONS {
                    option { key: "{l}", value: "{l}", selected: place() == l, "{l}" }
                }
            }
        }
    };
    rsx! {
        div { class: "af-group",
            h5 { "Parameters{whose}" }
            if list.is_empty() {
                p { class: "note", "None." }
            }
            for p in list.iter() {
                {rsx! { ParamView { key: "{p.pointer}", p: p.clone(), list: list.clone(), choices: choices.clone(), back: add_id.clone(), apply } }}
            }
            Adder {
                id: add_id.clone(),
                label: "New parameter name",
                button: "Add parameter",
                start: "",
                extra,
                on_add,
            }
        }
    }
}

#[component]
fn MediaView(m: Media, choices: Choices, whose: String, back: String, apply: Apply) -> Element {
    if let Some(lock) = &m.lock {
        return rsx! {
            div { class: "af-media",
                p { code { "{m.media}" } }
                p { class: "note", "Change it in Text mode. {lock}" }
            }
        };
    }
    let ptr = m.pointer.clone();
    rsx! {
        div { class: "af-media", role: "group", aria_label: "{m.media} body of {whose}",
            SchemaControl {
                label: "Schema of {m.media}",
                schema: m.schema.clone(),
                pointer: format!("{}/schema", m.pointer),
                key_id: id(&["media", &m.pointer, "schema"]),
                choices,
                apply,
            }
            button {
                class: "btn small ghost",
                r#type: "button",
                aria_label: "Remove the {m.media} body of {whose}",
                onclick: move |_| apply.call((ApiEdit::Remove { pointer: ptr.clone() }, back.clone())),
                "Remove"
            }
        }
    }
}

#[component]
fn Content(
    at: String,
    content: Vec<Media>,
    choices: Choices,
    whose: String,
    apply: Apply,
) -> Element {
    let Said(mut said) = use_context();
    let add_id = id(&["add-media", &at]);
    let (c2, a2, f2) = (content.clone(), at.clone(), add_id.clone());
    let on_add = use_callback(move |v: String| {
        let taken: Vec<String> = c2.iter().map(|c| c.media.clone()).collect();
        let why = media_problem(&v, &taken);
        if !why.is_empty() {
            said.set(why);
            focus_later(&f2);
            return false;
        }
        let to = id(&["media", &media_pointer(&a2, &v), "schema"]);
        apply.call((
            ApiEdit::AddContent {
                at: a2.clone(),
                media: v,
            },
            to,
        ));
        true
    });
    let start = if content.is_empty() {
        "application/json"
    } else {
        ""
    };
    rsx! {
        for m in content.iter() {
            {rsx! { MediaView { key: "{m.pointer}", m: m.clone(), choices: choices.clone(), whose: whose.clone(), back: add_id.clone(), apply } }}
        }
        Adder {
            id: add_id.clone(),
            label: "Media type",
            button: "Add a body to {whose}",
            start,
            extra: None,
            on_add,
        }
    }
}

#[component]
fn RequestBody(op: Operation, body: Option<Body>, choices: Choices, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let add_id = id(&["add-body", &op.pointer]);
    let (o2, f2) = (op.pointer.clone(), add_id.clone());
    let on_add = use_callback(move |v: String| {
        let why = media_problem(&v, &[]);
        if !why.is_empty() {
            said.set(why);
            focus_later(&f2);
            return false;
        }
        let to = id(&[
            "media",
            &media_pointer(&format!("{o2}/requestBody"), &v),
            "schema",
        ]);
        apply.call((
            ApiEdit::AddBody {
                at: o2.clone(),
                media: v,
            },
            to,
        ));
        true
    });
    let Some(b) = body else {
        return rsx! {
            div { class: "af-group",
                h5 { "Request body" }
                p { class: "note", "None." }
                Adder {
                    id: add_id.clone(),
                    label: "Media type",
                    button: "Add a request body to {op.key}",
                    start: "application/json",
                    extra: None,
                    on_add,
                }
            }
        };
    };
    let (bp, back) = (b.pointer.clone(), add_id.clone());
    let remove = rsx! {
        button {
            class: "btn small ghost",
            r#type: "button",
            aria_label: "Remove the request body of {op.key}",
            onclick: move |_| apply.call((ApiEdit::Remove { pointer: bp.clone() }, back.clone())),
            "Remove request body"
        }
    };
    if let Some(lock) = &b.lock {
        return rsx! {
            div { class: "af-group",
                h5 { "Request body" }
                p { class: "note", "The form leaves it to Text mode. {lock}" }
            }
        };
    }
    if let Some(r) = &b.reference {
        return rsx! {
            div { class: "af-group",
                h5 { "Request body" }
                p { class: "note", "Defined at {r}. Change it there, or in Text mode." }
                {remove}
            }
        };
    }
    let whose = format!("the request of {}", op.key);
    let (b3, req_id) = (b.clone(), id(&["body", &b.pointer, "required"]));
    let r2 = req_id.clone();
    let (b4, d_id) = (b.clone(), id(&["body", &b.pointer, "description"]));
    let d2 = d_id.clone();
    rsx! {
        div { class: "af-group",
            h5 { "Request body" }
            div { class: "mf-grid",
                if let Some(l) = b.locked.get("required") {
                    Locked { label: "Required", value: b.required.to_string(), lock: l.clone() }
                } else {
                    Check {
                        id: req_id.clone(),
                        label: "Required",
                        on: b.required,
                        on_commit: move |on: bool| apply.call((required_edit(&b3.pointer, on), r2.clone())),
                    }
                }
                if let Some(l) = b.locked.get("description") {
                    Locked { label: "Description", value: b.description.clone().unwrap_or_default(), lock: l.clone() }
                } else {
                    TextBox {
                        id: d_id.clone(),
                        label: "Description",
                        value: b.description.clone().unwrap_or_default(),
                        hint: None,
                        on_commit: move |v: String| {
                            if let Some(e) = text_edit(&format!("{}/description", b4.pointer), b4.description.as_deref(), &v, false) {
                                apply.call((e, d2.clone()));
                            }
                        },
                    }
                }
            }
            Content { at: b.pointer.clone(), content: b.content.clone(), choices, whose, apply }
            {remove}
        }
    }
}

#[component]
fn ResponseView(op: Operation, r: Response, choices: Choices, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let back = id(&["add-resp", &op.pointer]);
    let rp = r.pointer.clone();
    let remove = rsx! {
        button {
            class: "btn small ghost",
            r#type: "button",
            aria_label: "Remove the {r.status} response of {op.key}",
            onclick: move |_| apply.call((ApiEdit::Remove { pointer: rp.clone() }, back.clone())),
            "Remove {r.status}"
        }
    };
    if let Some(lock) = &r.lock {
        return rsx! {
            fieldset { class: "mf-field",
                legend { "Response {r.status}" }
                p { class: "note", "The form leaves this response to Text mode. {lock}" }
            }
        };
    }
    if let Some(x) = &r.reference {
        return rsx! {
            fieldset { class: "mf-field",
                legend { "Response {r.status}" }
                p { class: "note", "Defined at {x}. Change it there, or in Text mode." }
                {remove}
            }
        };
    }
    let whose = format!("the {} response of {}", r.status, op.key);
    let (r2, d_id) = (r.clone(), id(&["resp", &r.pointer, "description"]));
    let d2 = d_id.clone();
    rsx! {
        fieldset { class: "mf-field",
            legend { "Response {r.status}" }
            if let Some(l) = r.locked.get("description") {
                Locked { label: "Description", value: r.description.clone().unwrap_or_default(), lock: l.clone() }
            } else {
                TextBox {
                    id: d_id.clone(),
                    label: "Description",
                    value: r.description.clone().unwrap_or_default(),
                    hint: None,
                    on_commit: move |v: String| {
                        if v.trim().is_empty() {
                            said.set("A response has a description.".into());
                            return;
                        }
                        if let Some(e) = text_edit(&format!("{}/description", r2.pointer), r2.description.as_deref(), &v, false) {
                            apply.call((e, d2.clone()));
                        }
                    },
                }
            }
            Content { at: r.pointer.clone(), content: r.content.clone(), choices, whose, apply }
            {remove}
        }
    }
}

#[component]
fn OperationView(path: PathForm, op: Operation, choices: Choices, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let k = |what: &str| id(&["op", &op.pointer, what]);
    if let Some(lock) = &op.lock {
        return rsx! {
            fieldset { class: "mf-field af-op",
                legend { "{op.key}" }
                p { class: "note", "The form leaves this operation to Text mode. {lock}" }
            }
        };
    }
    let text = |label: &'static str, key: &'static str, hint: Option<&str>| {
        let now = match key {
            "summary" => op.summary.clone(),
            "operationId" => op.operation_id.clone(),
            _ => op.description.clone(),
        };
        let box_id = k(key);
        if let Some(l) = op.locked.get(key) {
            return rsx! { Locked { label, value: now.unwrap_or_default(), lock: l.clone() } };
        }
        let (ptr, b2) = (format!("{}/{key}", op.pointer), box_id.clone());
        let n2 = now.clone();
        rsx! {
            TextBox {
                id: box_id,
                label,
                value: now.unwrap_or_default(),
                hint: hint.map(str::to_string),
                on_commit: move |v: String| {
                    if let Some(e) = text_edit(&ptr, n2.as_deref(), &v, key != "description") {
                        apply.call((e, b2.clone()));
                    }
                },
            }
        }
    };
    let resp_id = id(&["add-resp", &op.pointer]);
    let (o2, f2) = (op.clone(), resp_id.clone());
    let on_resp = use_callback(move |v: String| {
        let taken: Vec<String> = o2.responses.iter().map(|r| r.status.clone()).collect();
        let why = status_problem(&v, &taken);
        if !why.is_empty() {
            said.set(why);
            focus_later(&f2);
            return false;
        }
        let to = id(&[
            "resp",
            &format!("{}/responses/{v}", o2.pointer),
            "description",
        ]);
        apply.call((
            ApiEdit::AddResponse {
                at: o2.pointer.clone(),
                status: v,
            },
            to,
        ));
        true
    });
    let back = if path.ops.len() > 1 {
        id(&["add-op", &path.path])
    } else {
        id(&["add-op", "path"])
    };
    let (pp, m) = (path.path.clone(), op.method.clone());
    let start = if op.responses.is_empty() { "200" } else { "" };
    let remove_id = k("remove");
    rsx! {
        fieldset { class: "mf-field af-op",
            legend { "{op.key}" }
            div { class: "mf-grid",
                {text("Summary", "summary", None)}
                {text("Operation id", "operationId", Some("A name for code, such as listOrders."))}
                {text("Description", "description", None)}
            }
            Params { at: op.pointer.clone(), list: op.params.clone(), choices: choices.clone(), whose: " of this operation", apply }
            RequestBody { op: op.clone(), body: op.body.clone(), choices: choices.clone(), apply }
            div { class: "af-group",
                h5 { "Responses" }
                if op.responses.is_empty() {
                    p { class: "note", "None yet. An operation lists at least one." }
                }
                for r in op.responses.iter() {
                    {rsx! { ResponseView { key: "{r.pointer}", op: op.clone(), r: r.clone(), choices: choices.clone(), apply } }}
                }
                Adder {
                    id: resp_id.clone(),
                    label: "Status",
                    button: "Add a response to {op.key}",
                    start,
                    extra: None,
                    on_add: on_resp,
                }
            }
            if !op.kept.is_empty() {
                p { class: "note", "Also has {op.kept.join(\", \")}. Change those in Text mode." }
            }
            button {
                class: "btn small ghost",
                r#type: "button",
                id: "{remove_id}",
                onclick: move |_| {
                    apply.call((ApiEdit::RemoveOperation { path: pp.clone(), method: m.clone() }, back.clone()))
                },
                "Remove {op.key}"
            }
        }
    }
}

#[component]
fn PathSection(path: PathForm, all: Vec<String>, choices: Choices, apply: Apply) -> Element {
    let Said(mut said) = use_context();
    let p = path;
    if let Some(lock) = &p.lock {
        return rsx! {
            section { class: "mf-schema",
                h4 { "{p.path}" }
                p { class: "note", "The form leaves this path to Text mode. {lock}" }
            }
        };
    }
    let (from, a2) = (p.path.clone(), all.clone());
    let taken: Vec<String> = p.ops.iter().map(|o| o.method.clone()).collect();
    rsx! {
        section { class: "mf-schema", aria_label: "Path {p.path}",
            h4 { class: "mono", "{p.path}" }
            TextBox {
                id: id(&["path", &p.pointer, "name"]),
                label: "Path",
                value: p.path.clone(),
                hint: Some("Write a parameter in braces, as in /orders/{id}.".to_string()),
                on_commit: move |v: String| {
                    let to = v.trim().to_string();
                    if to == from {
                        return;
                    }
                    let why = api_path_problem(&to, &a2);
                    if !why.is_empty() {
                        said.set(why);
                        return;
                    }
                    let f = id(&["path", &path_pointer(&to), "name"]);
                    apply.call((ApiEdit::RenamePath { from: from.clone(), to }, f));
                },
            }
            if !p.params.is_empty() {
                Params { at: p.pointer.clone(), list: p.params.clone(), choices: choices.clone(), whose: " shared by every operation here", apply }
            }
            for op in p.ops.iter() {
                {rsx! { OperationView { key: "{op.pointer}", path: p.clone(), op: op.clone(), choices: choices.clone(), apply } }}
            }
            if p.ops.len() < METHODS.len() {
                AddOperation { path: Some(p.path.clone()), taken, all: all.clone(), whose: "the path {p.path}", apply }
            }
            if !p.kept.is_empty() {
                p { class: "note", "Also has {p.kept.join(\", \")}. Change those in Text mode." }
            }
        }
    }
}

/// Adds an operation: to the path given, or to a new path the person names.
#[component]
fn AddOperation(
    path: Option<String>,
    taken: Vec<String>,
    all: Vec<String>,
    whose: String,
    apply: Apply,
) -> Element {
    let Said(mut said) = use_context();
    let free: Vec<&str> = METHODS
        .iter()
        .copied()
        .filter(|m| !taken.iter().any(|t| t == m))
        .collect();
    let first = free.first().copied().unwrap_or("get").to_string();
    let mut method = use_signal(move || first);
    let method_id = id(&["add-op-method", path.as_deref().unwrap_or("path")]);
    let picker = rsx! {
        div { class: "mf-control",
            label { r#for: "{method_id}", "Method" }
            select { id: "{method_id}", onchange: move |e| method.set(e.value()),
                for m in free.iter() {
                    option { key: "{m}", value: "{m}", selected: method() == *m, "{m.to_uppercase()}" }
                }
            }
        }
    };
    let target = |p: &str, m: &str| id(&["op", &format!("{}/{m}", path_pointer(p)), "summary"]);
    if let Some(p) = path {
        let go_id = id(&["add-op", &p]);
        return rsx! {
            div { class: "mf-add", role: "group", aria_label: "New operation of {whose}",
                {picker}
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "{go_id}",
                    onclick: move |_| {
                        let m = method.peek().clone();
                        apply.call((ApiEdit::AddOperation { path: p.clone(), method: m.clone() }, target(&p, &m)));
                    },
                    "Add an operation to {p}"
                }
            }
        };
    }
    let new_id = id(&["add-op", "path"]);
    let f2 = new_id.clone();
    let on_add = use_callback(move |v: String| {
        let why = api_path_problem(&v, &all);
        if !why.is_empty() {
            said.set(why);
            focus_later(&f2);
            return false;
        }
        let m = method.peek().clone();
        let to = target(&v, &m);
        apply.call((ApiEdit::AddOperation { path: v, method: m }, to));
        true
    });
    rsx! {
        Adder {
            id: new_id,
            label: "New path",
            button: "Add operation",
            start: "/",
            extra: picker,
            on_add,
        }
    }
}

/// The Link it button for a file. It stays in the page when this person may not link, and says
/// why beside it.
#[component]
pub(super) fn LinkIt(
    path: String,
    control: Control,
    place: String,
    on_link: EventHandler<String>,
) -> Element {
    let Said(mut said) = use_context();
    let bad = path_problem(&path);
    let reason = if bad.is_empty() {
        control.reason.clone()
    } else {
        bad.clone()
    };
    let off = !bad.is_empty() || !control.enabled;
    let note_id = control_id(&format!("{place}|{path}|why"));
    let button_id = control_id(&format!("{place}|{path}"));
    let p2 = path.clone();
    let r2 = reason.clone();
    rsx! {
        span { class: "mini",
            button {
                class: "btn small",
                r#type: "button",
                id: "{button_id}",
                aria_label: "Link {path} to this feature",
                "aria-disabled": off.then_some("true"),
                "aria-describedby": off.then(|| note_id.clone()),
                onclick: move |_| if off { said.set(r2.clone()) } else { on_link.call(p2.clone()) },
                "Link it"
            }
            if off {
                span { class: "note control-reason", id: "{note_id}", " {reason}" }
            }
        }
    }
}

#[component]
fn NamedView(n: Named, docs: Vec<DocRow>, on_open: EventHandler<u32>) -> Element {
    let Some(a) = n.doc else {
        return rsx! {
            span { code { "{n.reference}" } " " span { class: "note", "(not linked)" } }
        };
    };
    let title = docs
        .iter()
        .find(|d| d.a == a)
        .map_or_else(|| n.path.clone(), |d| d.title.clone());
    rsx! {
        button {
            class: "btn small ghost",
            r#type: "button",
            aria_label: "Open {n.path} in the editor",
            onclick: move |_| on_open.call(a),
            "{title}"
        }
    }
}

#[component]
fn Sides(list: Vec<Named>, docs: Vec<DocRow>, on_open: EventHandler<u32>) -> Element {
    if list.is_empty() {
        return rsx! { span { class: "note", "None" } };
    }
    rsx! {
        ul { class: "plain-list",
            for (i, n) in list.into_iter().enumerate() {
                li { key: "{i}", NamedView { n, docs: docs.clone(), on_open } }
            }
        }
    }
}

/// The preview for an API text among the feature's artifacts.
#[component]
pub(super) fn ApiPreviewView(
    read: Result<ApiPreview, String>,
    docs: Vec<DocRow>,
    link: Control,
    on_link: EventHandler<String>,
    on_open: EventHandler<u32>,
) -> Element {
    let p = match read {
        Ok(p) => p,
        Err(why) => return rsx! { p { "{why}" } },
    };
    let rels = rel_lines(&docs, &p);
    rsx! {
        div { class: "mf-preview api-preview",
            if p.ops.is_empty() {
                p { class: "note", "No endpoints yet." }
            } else {
                div { class: "table-scroll", tabindex: "0", role: "group", aria_label: "Endpoints",
                    table { class: "mf-table",
                        caption { "Endpoints" }
                        thead {
                            tr {
                                th { scope: "col", "Method" }
                                th { scope: "col", "Path" }
                                th { scope: "col", "Summary" }
                                th { scope: "col", "Accepts" }
                                th { scope: "col", "Returns" }
                            }
                        }
                        tbody {
                            for o in p.ops.iter() {
                                {
                                    let (m, path) = split_key(&o.key);
                                    rsx! {
                                        tr { key: "{o.key}",
                                            td { class: "af-method", "{m}" }
                                            th { scope: "row", code { "{path}" } }
                                            td { "{o.summary.clone().unwrap_or_default()}" }
                                            td { Sides { list: o.accepts.clone(), docs: docs.clone(), on_open } }
                                            td { Sides { list: o.returns.clone(), docs: docs.clone(), on_open } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            h4 { "Relations once this is merged" }
            p { class: "note",
                "Read from this text the way ingest reads the file on the default branch, so the artifact page shows the same once the pull request merges."
            }
            if rels.is_empty() {
                p { class: "note", "None: no endpoint accepts or returns a linked artifact." }
            } else {
                ul { class: "plain-list mf-refs",
                    for (i, l) in rels.iter().enumerate() {
                        li { key: "{i}", "{l}" }
                    }
                }
            }
            if !p.unlinked.is_empty() {
                section { class: "docs-unlinked", aria_label: "Files named here that are not linked",
                    h4 { "Mentioned but not linked" }
                    p { class: "note", "Link a file to make its relation count." }
                    ul { class: "plain-list",
                        for u in p.unlinked.iter() {
                            li { key: "{u}", class: "af-unlinked",
                                code { "{u}" }
                                " "
                                LinkIt { path: u.clone(), control: link.clone(), place: "preview-link", on_link }
                            }
                        }
                    }
                }
            }
        }
    }
}
