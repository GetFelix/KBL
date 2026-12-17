//! The model form and preview (docs/design/spec-editor.md#forms-for-models), a port of
//! `model-form-view.ts` and `model-preview.ts`.
//!
//! The form holds no copy of the schema. A control asks for a change when it is committed (on
//! change, not on each key); the core turns the change into a small replacement of the text,
//! which is typed into the one text box, so the draft keeps it and undo covers it. The form is
//! then drawn again from the new text and the keyboard goes back to the control that made the
//! change, found by an id built from the schema, the field and the control.

use dioxus::prelude::*;

use crate::logic::feature_docs::DocRow;
use crate::logic::feature_graph::{cell_x, cell_y, clip, edge_path, extent, geometry};
use crate::logic::features::Control;
use crate::logic::model_form::{
    Edit, Field, Form, Keyword, RefGraph, SchemaForm, TYPES, def_pointer, enum_edit, enum_text,
    graph_lines, items_edit, keyword_edit, model_edit, name_problem, ref_choices,
    schema_description_edit, type_words,
};
use crate::logic::plural;

use super::feature_dialogs::Said;

const NOTE: &str = "Each change is made in the text, so undo and redo cover the form and the text alike. Problems are checked for the fields this editor edits; the repo’s own checks can find more.";

/// A stable id for a control: the same schema, field and control get the same id each time the
/// form is drawn, whatever the text around them.
pub(super) fn control_id(key: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("mf-{h:016x}")
}

fn field_key(s: &SchemaForm, f: &str, what: &str) -> String {
    control_id(&format!("field|{}|{f}|{what}", s.pointer))
}

fn add_key(s: &SchemaForm) -> String {
    control_id(&format!("add|{}|name", s.pointer))
}

fn schema_key(pointer: &str) -> String {
    control_id(&format!("schema|{pointer}|description"))
}

/// Types the replacement into the text box, then puts the keyboard on `focus` once the form is
/// drawn again. The new control may not be there yet, so it is looked for a few times; when it
/// never comes, the first control of the form takes the keyboard.
pub(super) fn type_and_focus(start: usize, end: usize, text: &str, focus: &str) {
    let t = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    document::eval(&format!(
        "const b = document.getElementById('editor-text'); if (b) {{ b.focus({{ preventScroll: true }}); b.setSelectionRange({start}, {end}); \
         const ok = {t} ? document.execCommand('insertText', false, {t}) : ({start} === {end} || document.execCommand('delete')); \
         if (!ok) {{ b.setRangeText({t}, {start}, {end}, 'end'); b.dispatchEvent(new Event('input', {{ bubbles: true }})); }} }} \
         {}",
        focus_script(focus)
    ));
}

fn focus_script(id: &str) -> String {
    format!(
        "let n = 0; const go = () => {{ const e = document.getElementById('{id}'); \
         if (e && !e.closest('[disabled]')) {{ e.focus({{ preventScroll: false }}); return; }} \
         if (++n < 20) {{ setTimeout(go, 40); return; }} \
         document.querySelector('#model-form input, #model-form select, #model-form button')?.focus(); }}; setTimeout(go, 0);"
    )
}

pub(super) fn focus_later(id: &str) {
    document::eval(&focus_script(id));
}

#[component]
pub(super) fn ModelForm(
    doc: DocRow,
    docs: Vec<DocRow>,
    text: String,
    edit: Control,
    read: Result<Form, String>,
) -> Element {
    let Said(mut said) = use_context();
    let path = doc.path.clone();
    let (t, ed) = (text.clone(), edit.clone());
    let apply = use_callback(move |(e, focus): (Edit, String)| {
        if !ed.enabled {
            said.set(ed.reason.clone());
            return;
        }
        match model_edit(&path, &t, &e) {
            Ok(r) => type_and_focus(r.start, r.end, &r.text, &focus),
            Err(why) => {
                said.set(why);
                focus_later(&focus);
            }
        }
    });
    let locked = (!edit.enabled).then(|| edit.reason.clone());
    let note = form_note(&read, &edit);
    rsx! {
        div { class: "model-form", id: "model-form", role: "region", aria_label: "Form",
            FormHistory { edit: edit.clone() }
            p { class: "note", "{note}" }
            if let Ok(form) = &read {
                fieldset { class: "model-form-body", disabled: locked.is_some(),
                    legend { class: "sr-only", "Schemas" }
                    for s in form.schemas.iter() {
                        {
                            let choices = ref_choices(&doc, form, &docs);
                            rsx! { SchemaView { key: "{s.pointer}", schema: s.clone(), choices, apply } }
                        }
                    }
                    AddDef { form: form.clone(), apply }
                }
            }
        }
    }
}

/// Undo and Redo for a form: the text box's own history, which holds the form's changes too.
#[component]
pub(super) fn FormHistory(edit: Control) -> Element {
    let Said(mut said) = use_context();
    let ed = edit.clone();
    let history = use_callback(move |undo: bool| {
        if !ed.enabled {
            said.set(ed.reason.clone());
            return;
        }
        let (cmd, none, back) = if undo {
            ("undo", "Nothing to undo.", "form-undo")
        } else {
            ("redo", "Nothing to redo.", "form-redo")
        };
        spawn(async move {
            let changed: bool = document::eval(&format!(
                "const b = document.getElementById('editor-text'); if (!b) return false; const before = b.value; \
                 b.focus({{ preventScroll: true }}); document.execCommand('{cmd}'); \
                 setTimeout(() => document.getElementById('{back}')?.focus(), 0); return b.value !== before;"
            ))
            .join()
            .await
            .unwrap_or(true);
            if !changed {
                said.set(none.into());
            }
        });
    });
    let locked = !edit.enabled;
    rsx! {
        div { class: "editor-bar", role: "group", aria_label: "Form history",
            button {
                class: "btn small",
                r#type: "button",
                id: "form-undo",
                "aria-disabled": locked.then_some("true"),
                onclick: move |_| history.call(true),
                "Undo"
            }
            button {
                class: "btn small",
                r#type: "button",
                id: "form-redo",
                "aria-disabled": locked.then_some("true"),
                onclick: move |_| history.call(false),
                "Redo"
            }
        }
    }
}

/// A labelled menu of (value, label) choices that asks for a change when one is picked.
#[component]
pub(super) fn Choice(
    id: String,
    label: String,
    value: String,
    options: Vec<(String, String)>,
    on_commit: EventHandler<String>,
) -> Element {
    rsx! {
        div { class: "mf-control",
            label { r#for: "{id}", "{label}" }
            select {
                id: "{id}",
                onchange: move |e| on_commit.call(e.value()),
                for (v, l) in options.iter() {
                    option { key: "{v}", value: "{v}", selected: *v == value, "{l}" }
                }
            }
        }
    }
}

/// A labelled box to tick.
#[component]
pub(super) fn Check(id: String, label: String, on: bool, on_commit: EventHandler<bool>) -> Element {
    rsx! {
        div { class: "mf-control mf-check",
            input {
                id: "{id}",
                r#type: "checkbox",
                checked: on,
                onchange: move |e| on_commit.call(e.checked()),
            }
            label { r#for: "{id}", "{label}" }
        }
    }
}

/// The note under a form's history: why there is no form, why it is read only, or how it works.
pub(super) fn form_note<T>(read: &Result<T, String>, edit: &Control) -> String {
    match read {
        Err(why) => why.clone(),
        Ok(_) if !edit.enabled => edit.reason.clone(),
        Ok(_) => NOTE.into(),
    }
}

#[component]
fn SchemaView(
    schema: SchemaForm,
    choices: Vec<(String, String)>,
    apply: Callback<(Edit, String)>,
) -> Element {
    let s = schema;
    let head = s.heading();
    if let Some(lock) = &s.lock {
        return rsx! {
            section { class: "mf-schema",
                h4 { "{head}" }
                p { class: "note", "The form leaves this schema to Text mode. {lock}" }
            }
        };
    }
    let objectish = s.kind.as_deref().is_none_or(|k| k == "object");
    let combos: Vec<String> = s
        .combos
        .iter()
        .map(|c| {
            let members: Vec<&str> = c.members.iter().map(|m| m.label.as_str()).collect();
            let list = if members.is_empty() {
                "none".to_string()
            } else {
                members.join(", ")
            };
            format!("{}: {list}. Change it in Text mode.", c.keyword)
        })
        .collect();
    let s2 = s.clone();
    let desc_id = schema_key(&s.pointer);
    rsx! {
        section { class: "mf-schema",
            h4 { "{head}" }
            TextBox {
                id: desc_id.clone(),
                label: "Description",
                value: s.description.clone().unwrap_or_default(),
                hint: None,
                on_commit: move |v: String| {
                    if let Some(e) = schema_description_edit(&s2, &v) {
                        apply.call((e, desc_id.clone()));
                    }
                },
            }
            if let Some(k) = s.kind.as_ref().filter(|k| *k != "object") {
                p { class: "note", "Type: {k}." }
            }
            for f in s.fields.iter() {
                {rsx! { FieldView { key: "{f.name}", schema: s.clone(), field: f.clone(), choices: choices.clone(), apply } }}
            }
            if objectish {
                AddField { schema: s.clone(), apply }
            }
            for (i, c) in combos.iter().enumerate() {
                p { key: "{i}", class: "note", "{c}" }
            }
            if !s.kept.is_empty() {
                p { class: "note", "Also has {s.kept.join(\", \")}. Change those in Text mode." }
            }
        }
    }
}

#[component]
pub(super) fn TextBox(
    id: String,
    label: String,
    value: String,
    hint: Option<String>,
    on_commit: EventHandler<String>,
) -> Element {
    let hint_id = format!("{id}-hint");
    rsx! {
        div { class: "mf-control",
            label { r#for: "{id}", "{label}" }
            input {
                id: "{id}",
                r#type: "text",
                autocomplete: "off",
                spellcheck: "false",
                value: "{value}",
                "aria-describedby": hint.is_some().then(|| hint_id.clone()),
                onchange: move |e| on_commit.call(e.value()),
            }
            if let Some(h) = &hint {
                span { class: "note", id: "{hint_id}", "{h}" }
            }
        }
    }
}

#[component]
fn TypeSelect(
    id: String,
    label: String,
    value: String,
    none: String,
    on_commit: EventHandler<String>,
) -> Element {
    rsx! {
        div { class: "mf-control",
            label { r#for: "{id}", "{label}" }
            select {
                id: "{id}",
                onchange: move |e| on_commit.call(e.value()),
                option { value: "", selected: value.is_empty(), "{none}" }
                for t in TYPES {
                    option { key: "{t}", value: "{t}", selected: value == t, "{t}" }
                }
            }
        }
    }
}

#[component]
fn FieldView(
    schema: SchemaForm,
    field: Field,
    choices: Vec<(String, String)>,
    apply: Callback<(Edit, String)>,
) -> Element {
    let Said(mut said) = use_context();
    let (s, f) = (schema, field);
    let k = |what: &str| field_key(&s, &f.name, what);
    let legend = rsx! {
        legend {
            "{f.name}"
            if f.required {
                span { class: "mf-required", " required" }
            }
        }
    };
    if let Some(lock) = &f.lock {
        return rsx! {
            fieldset { class: "mf-field", disabled: true,
                {legend}
                p { class: "note", "The form leaves this field to Text mode. {lock}" }
            }
        };
    }
    let set = move |kw: Keyword, id: String, f: Field| {
        move |v: String| {
            if let Some(e) = keyword_edit(&f, kw, &v) {
                apply.call((e, id.clone()));
            }
        }
    };
    let taken: Vec<String> = s.fields.iter().map(|x| x.name.clone()).collect();
    let (s1, f1) = (s.clone(), f.clone());
    let rename = move |v: String| {
        if v == f1.name {
            return;
        }
        let why = name_problem(&v, &taken);
        if !why.is_empty() {
            said.set(why);
            return;
        }
        let to = field_key(&s1, &v, "name");
        apply.call((
            Edit::RenameField {
                schema: s1.pointer.clone(),
                from: f1.name.clone(),
                to: v,
            },
            to,
        ));
    };
    let (s2, f2, req_id) = (s.clone(), f.clone(), k("required"));
    let r2 = req_id.clone();
    let (f3, enum_id) = (f.clone(), k("enum"));
    let e2 = enum_id.clone();
    let (f4, items_id) = (f.clone(), k("items"));
    let i2 = items_id.clone();
    let (f5, ref_id) = (f.clone(), k("ref"));
    let rf2 = ref_id.clone();
    let mut all = choices.clone();
    if let Some(r) = &f.reference
        && !all.iter().any(|(v, _)| v == r)
    {
        all.push((r.clone(), format!("{r}, as written")));
    }
    let now_ref = f.reference.clone().unwrap_or_default();
    let (s6, f6, back) = (s.clone(), f.clone(), add_key(&s));
    let show_format = f.kind.as_deref() == Some("string") || f.format.is_some();
    rsx! {
        fieldset { class: "mf-field",
            {legend}
            div { class: "mf-grid",
                TextBox { id: k("name"), label: "Name", value: f.name.clone(), hint: None, on_commit: rename }
                if let Some(tl) = &f.type_lock {
                    p { class: "note", "{tl}" }
                } else {
                    TypeSelect {
                        id: k("type"),
                        label: "Type",
                        value: f.kind.clone().unwrap_or_default(),
                        none: "Not set",
                        on_commit: set(Keyword::Type, k("type"), f.clone()),
                    }
                }
                div { class: "mf-control mf-check",
                    input {
                        id: "{req_id}",
                        r#type: "checkbox",
                        checked: f.required,
                        onchange: move |e| {
                            apply.call((
                                Edit::Required { schema: s2.pointer.clone(), name: f2.name.clone(), on: e.checked() },
                                r2.clone(),
                            ))
                        },
                    }
                    label { r#for: "{req_id}", "Required" }
                }
                TextBox {
                    id: k("description"),
                    label: "Description",
                    value: f.description.clone().unwrap_or_default(),
                    hint: None,
                    on_commit: set(Keyword::Description, k("description"), f.clone()),
                }
                if show_format {
                    TextBox {
                        id: k("format"),
                        label: "Format",
                        value: f.format.clone().unwrap_or_default(),
                        hint: Some("For example date-time, email or uri.".to_string()),
                        on_commit: set(Keyword::Format, k("format"), f.clone()),
                    }
                }
                if let Some(el) = &f.enum_lock {
                    p { class: "note", "Allowed values: {el}" }
                } else {
                    TextBox {
                        id: enum_id.clone(),
                        label: "Allowed values",
                        value: enum_text(f.choices.as_deref()),
                        hint: Some("Separate them with commas. Leave it empty for any value.".to_string()),
                        on_commit: move |v: String| {
                            if let Some(e) = enum_edit(&f3, &v) {
                                apply.call((e, e2.clone()));
                            }
                        },
                    }
                }
                div { class: "mf-control",
                    label { r#for: "{ref_id}", "Refers to" }
                    select {
                        id: "{ref_id}",
                        onchange: move |e| {
                            if let Some(x) = keyword_edit(&f5, Keyword::Ref, &e.value()) {
                                apply.call((x, rf2.clone()));
                            }
                        },
                        option { value: "", selected: now_ref.is_empty(), "Nothing" }
                        for (v, l) in all.iter() {
                            option { key: "{v}", value: "{v}", selected: *v == now_ref, "{l}" }
                        }
                    }
                }
                if f.kind.as_deref() == Some("array") {
                    if let Some(ir) = &f.items_ref {
                        p { class: "note", "Each item refers to {ir}." }
                    } else {
                        TypeSelect {
                            id: items_id.clone(),
                            label: "Type of each item",
                            value: f.items_type.clone().unwrap_or_default(),
                            none: "Any",
                            on_commit: move |v: String| {
                                if let Some(e) = items_edit(&f4, &v) {
                                    apply.call((e, i2.clone()));
                                }
                            },
                        }
                    }
                }
            }
            if !f.kept.is_empty() {
                p { class: "note", "Also has {f.kept.join(\", \")}. Change those in Text mode." }
            }
            button {
                class: "btn small ghost",
                r#type: "button",
                id: "{k(\"remove\")}",
                onclick: move |_| {
                    apply.call((
                        Edit::RemoveField { schema: s6.pointer.clone(), name: f6.name.clone() },
                        back.clone(),
                    ))
                },
                "Remove {f.name}"
            }
        }
    }
}

#[component]
fn AddField(schema: SchemaForm, apply: Callback<(Edit, String)>) -> Element {
    let Said(mut said) = use_context();
    let s = schema;
    let whose = if s.pointer.is_empty() {
        "the whole file".to_string()
    } else {
        s.name.clone()
    };
    let mut name = use_signal(String::new);
    let mut kind = use_signal(|| "string".to_string());
    let name_id = add_key(&s);
    let type_id = control_id(&format!("add|{}|type", s.pointer));
    let n2 = name_id.clone();
    let add = use_callback(move |()| {
        let v = name.peek().clone();
        let taken: Vec<String> = s.fields.iter().map(|x| x.name.clone()).collect();
        let why = name_problem(&v, &taken);
        if !why.is_empty() {
            said.set(why);
            focus_later(&n2);
            return;
        }
        let to = field_key(&s, &v, "type");
        name.set(String::new());
        apply.call((
            Edit::AddField {
                schema: s.pointer.clone(),
                name: v,
                kind: kind.peek().clone(),
            },
            to,
        ));
    });
    rsx! {
        div { class: "mf-add", role: "group", aria_label: "New field of {whose}",
            div { class: "mf-control",
                label { r#for: "{name_id}", "New field name" }
                input {
                    id: "{name_id}",
                    r#type: "text",
                    autocomplete: "off",
                    spellcheck: "false",
                    value: "{name}",
                    oninput: move |e| name.set(e.value()),
                    onkeydown: move |e: KeyboardEvent| {
                        if e.key() == Key::Enter {
                            e.prevent_default();
                            add.call(());
                        }
                    },
                }
            }
            div { class: "mf-control",
                label { r#for: "{type_id}", "Its type" }
                select { id: "{type_id}", onchange: move |e| kind.set(e.value()),
                    for t in TYPES {
                        option { key: "{t}", value: "{t}", selected: kind() == t, "{t}" }
                    }
                }
            }
            button { class: "btn small", r#type: "button", onclick: move |_| add.call(()), "Add field to {whose}" }
        }
    }
}

#[component]
fn AddDef(form: Form, apply: Callback<(Edit, String)>) -> Element {
    let Said(mut said) = use_context();
    let mut name = use_signal(String::new);
    let mut kind = use_signal(|| "object".to_string());
    let f = form;
    let add = use_callback(move |()| {
        let v = name.peek().clone();
        let taken: Vec<String> = f
            .schemas
            .iter()
            .filter(|s| !s.pointer.is_empty())
            .map(|s| s.name.clone())
            .collect();
        let why = name_problem(&v, &taken).replace("field", "definition");
        if !why.is_empty() {
            said.set(why);
            focus_later("add-def");
            return;
        }
        let to = schema_key(&def_pointer(&f, &v));
        name.set(String::new());
        apply.call((
            Edit::AddDef {
                name: v,
                kind: kind.peek().clone(),
            },
            to,
        ));
    });
    rsx! {
        section { class: "mf-schema", aria_label: "New definition",
            h4 { "New definition" }
            div { class: "mf-add",
                div { class: "mf-control",
                    label { r#for: "add-def", "Name" }
                    input {
                        id: "add-def",
                        r#type: "text",
                        autocomplete: "off",
                        spellcheck: "false",
                        value: "{name}",
                        oninput: move |e| name.set(e.value()),
                        onkeydown: move |e: KeyboardEvent| {
                            if e.key() == Key::Enter {
                                e.prevent_default();
                                add.call(());
                            }
                        },
                    }
                }
                div { class: "mf-control",
                    label { r#for: "add-def-type", "Type" }
                    select { id: "add-def-type", onchange: move |e| kind.set(e.value()),
                        for t in TYPES {
                            option { key: "{t}", value: "{t}", selected: kind() == t, "{t}" }
                        }
                    }
                }
                button { class: "btn small", r#type: "button", onclick: move |_| add.call(()), "Add definition" }
            }
        }
    }
}

/// The preview of a model: each schema's fields as a table, and the references between schemas
/// drawn with the dependency graph's layout, with the same facts as a list under it.
#[component]
pub(super) fn ModelPreview(read: Result<Form, String>, graph: Option<RefGraph>) -> Element {
    let form = match read {
        Ok(f) => f,
        Err(why) => return rsx! { p { "{why}" } },
    };
    let lines = graph.as_ref().map(graph_lines).unwrap_or_default();
    rsx! {
        div { class: "mf-preview",
            for s in form.schemas.iter() {
                {rsx! { SchemaTable { key: "{s.pointer}", schema: s.clone() } }}
            }
            h4 { "References" }
            if let Some(g) = graph.as_ref().filter(|_| !lines.is_empty()) {
                div { class: "graph-scroll", tabindex: "0", role: "group", aria_label: "Reference graph",
                    RefDrawing { graph: g.clone(), count: lines.len() }
                }
                ul { class: "plain-list mf-refs",
                    for (i, l) in lines.iter().enumerate() {
                        li { key: "{i}", "{l}" }
                    }
                }
                if g.omitted > 0 {
                    p { class: "note",
                        if g.omitted == 1 {
                            "1 more reference is not drawn, to keep the drawing readable."
                        } else {
                            "{g.omitted} more references are not drawn, to keep the drawing readable."
                        }
                    }
                }
            } else {
                p { class: "note", "No schema refers to another." }
            }
        }
    }
}

#[component]
fn SchemaTable(schema: SchemaForm) -> Element {
    let s = schema;
    let head = s.heading();
    if s.fields.is_empty() {
        let none = match &s.kind {
            Some(k) => format!("A {k} with no fields."),
            None => "No fields.".into(),
        };
        return rsx! {
            div { class: "mf-empty",
                h4 { "{head}" }
                p { class: "note", "{none}" }
            }
        };
    }
    rsx! {
        div { class: "table-scroll", tabindex: "0", role: "group", aria_label: "{head}",
            table { class: "mf-table",
                caption { "{head}" }
                thead {
                    tr {
                        th { scope: "col", "Field" }
                        th { scope: "col", "Type" }
                        th { scope: "col", "Required" }
                        th { scope: "col", "Description" }
                    }
                }
                tbody {
                    for f in s.fields.iter() {
                        tr { key: "{f.name}",
                            th { scope: "row", class: "mono", "{f.name}" }
                            td { "{type_words(f)}" }
                            td { if f.required { "Yes" } else { "No" } }
                            td { "{f.description.clone().unwrap_or_default()}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RefDrawing(graph: RefGraph, count: usize) -> Element {
    let g = graph;
    let cells: Vec<(u32, u32)> = g.nodes.iter().map(|n| (n.col, n.row)).collect();
    let (w, h) = extent(&cells);
    // The referenced schema sits to the left, so each line runs from it to the schema using it.
    let edges: Vec<(String, String)> = g
        .edges
        .iter()
        .map(|&(from, to)| {
            let (a, b) = (&g.nodes[to], &g.nodes[from]);
            (
                format!("{from}-{to}"),
                edge_path((a.col, a.row), (b.col, b.row)),
            )
        })
        .collect();
    let label = format!(
        "Reference graph: {}, listed below.",
        plural(count, "reference", "references")
    );
    rsx! {
        svg {
            class: "graph-canvas mf-graph",
            width: "{w}",
            height: "{h}",
            view_box: "0 0 {w} {h}",
            role: "img",
            "aria-label": "{label}",
            for (key, d) in edges {
                path { key: "{key}", class: "edge", d: "{d}", fill: "none" }
            }
            for (i, n) in g.nodes.iter().enumerate() {
                g {
                    key: "{i}",
                    class: if n.external { "gnode mf-external" } else { "gnode" },
                    transform: "translate({cell_x(n.col)} {cell_y(n.row)})",
                    rect { class: "gbox", width: "{geometry::W}", height: "{geometry::H}", rx: "6" }
                    text { class: "gline1", x: "10", y: "22", "{clip(&n.label, 28)}" }
                    text { class: "gline2", x: "10", y: "40", if n.external { "another file" } else { "this file" } }
                }
            }
        }
    }
}
