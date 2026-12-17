//! The forms that make a feature and change one, from the TypeScript page's `feature-form-dialogs.ts`:
//! New feature on the list, and Link spec, Change owner and Raise budget on a feature page. Each
//! checks its fields with `logic::feature_forms`, sends with the viewer's token, puts a problem
//! next to the field it is about and keeps what was typed.

use dioxus::prelude::*;

use super::feature_dialogs::{Go, Said, Shell, close, focus, typing};
use crate::app::{self, EditKind, Store};
use crate::logic::feature_forms::{
    DEFAULT_DEPTH, DEFAULT_ITEMS, DEFAULT_SOURCE, FORM_DEPTH, FORM_ITEMS, FORM_TITLE, FormField,
    Invalid, NewFeatureForm, SourceChoices, SpecStart, budget_request, created_id,
    link_spec_request, new_feature_request, new_spec_path, new_spec_requests, owner_request,
    refused_field, suggested_spec_path,
};
use crate::logic::features::{FeaturePage, Request};

const ERROR_ID: &str = "ff-error";

/// The element id of a field's input.
fn input_id(f: FormField) -> &'static str {
    match f {
        FormField::Title => "ff-title",
        FormField::Source => "ff-source",
        FormField::Repo => "ff-repo",
        FormField::Owner => "ff-owner",
        FormField::Upstream => "ff-upstream",
        FormField::Items => "ff-items",
        FormField::Depth => "ff-depth",
        FormField::Path => "ff-path",
    }
}

/// The form's one problem and the field it marks.
#[derive(Clone, Copy, PartialEq)]
struct Check {
    bad: Signal<Option<FormField>>,
    error: Signal<String>,
}

impl Check {
    fn new() -> Self {
        Check {
            bad: Signal::new(None),
            error: Signal::new(String::new()),
        }
    }

    /// A form check: the problem next to its field, and the focus on it.
    fn invalid(mut self, i: Invalid) {
        self.bad.set(Some(i.field));
        self.error.set(i.problem);
        focus(input_id(i.field));
    }

    /// A refusal: the field the tracker's reason names, else `first`, marked; the focus stays.
    fn refused(mut self, why: String, body: &serde_json::Value, first: FormField) {
        let field = body
            .get("why")
            .and_then(serde_json::Value::as_str)
            .and_then(refused_field)
            .unwrap_or(first);
        self.bad.set(Some(field));
        self.error.set(why);
    }

    fn clear(mut self) {
        self.bad.set(None);
        self.error.set(String::new());
    }

    /// The hint, and the error when it is about this field, so both are read with it.
    fn described(&self, f: FormField) -> String {
        let id = input_id(f);
        if *self.bad.read() == Some(f) {
            format!("{id}-hint {ERROR_ID}")
        } else {
            format!("{id}-hint")
        }
    }

    fn marked(&self, f: FormField) -> Option<&'static str> {
        (*self.bad.read() == Some(f)).then_some("true")
    }

    /// Editing a field takes its mark off; the words stay until the next press.
    fn edited(mut self, f: FormField) {
        if *self.bad.peek() == Some(f) {
            self.bad.set(None);
        }
    }
}

/// A labelled field with the hint its input is described by.
#[component]
fn Field(
    field: FormField,
    label: String,
    hint: String,
    required: bool,
    children: Element,
) -> Element {
    let id = input_id(field);
    rsx! {
        div { class: "field",
            label { class: "field-label", r#for: "{id}",
                "{label}"
                if !required { " (optional)" }
            }
            {children}
            p { class: "hint field-hint", id: "{id}-hint", "{hint}" }
        }
    }
}

/// A one-line text input bound to `value`.
#[component]
fn Text(
    field: FormField,
    value: Signal<String>,
    check: Check,
    required: bool,
    numeric: Option<bool>,
    placeholder: Option<String>,
    list: Option<String>,
    maxlength: Option<usize>,
) -> Element {
    let store: Store = use_context();
    let mut value = value;
    rsx! {
        input {
            id: input_id(field),
            r#type: "text",
            autocomplete: "off",
            spellcheck: "false",
            inputmode: (numeric == Some(true)).then_some("numeric"),
            placeholder,
            list,
            maxlength: maxlength.map(|m| m.to_string()),
            "aria-required": required.then_some("true"),
            "aria-describedby": check.described(field),
            "aria-invalid": check.marked(field),
            value: "{value}",
            onfocus: move |_| typing(store, true),
            onblur: move |_| typing(store, false),
            oninput: move |e| {
                check.edited(field);
                value.set(e.value());
            },
        }
    }
}

/// The error line and the two buttons.
#[component]
fn Foot(check: Check, label: String, busy: bool) -> Element {
    let store: Store = use_context();
    rsx! {
        p { class: "field-error", id: ERROR_ID, role: "alert", "{check.error}" }
        div { class: "btns end",
            button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
            Go { label, busy, danger: false }
        }
    }
}

/// Sends `r` from the dialog's own scope, so the answer lands even when a redraw moves the
/// button. `done` gets the tracker's answer.
fn send(
    store: Store,
    mut busy: Signal<bool>,
    check: Check,
    first: FormField,
    r: Request,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    busy.set(true);
    let scope = dioxus::dioxus_core::current_scope_id();
    dioxus::dioxus_core::Runtime::current().in_scope(scope, || {
        spawn(async move {
            let got = app::feature_send(store, r).await;
            busy.set(false);
            match got {
                Ok(body) => done(body),
                Err((why, body)) => check.refused(why, &body, first),
            }
        });
    });
}

/// The New feature dialog. The team's sources fill in when the tracker answers; until then, and
/// when they cannot be read, the form offers GitHub, the tracker's default.
#[component]
pub(super) fn Create(request_key: String) -> Element {
    let mut store: Store = use_context();
    let person = app::signed_in(store).unwrap_or_default();
    let people = use_hook(|| app::known_people(store));
    let title = use_signal(String::new);
    let mut source = use_signal(String::new);
    let repo = use_signal(String::new);
    let owner = use_signal(|| person.clone());
    let upstream = use_signal(String::new);
    let items = use_signal(String::new);
    let depth = use_signal(String::new);
    let mut spec = use_signal(SpecStart::default);
    let spec_path = use_signal(String::new);
    let check = use_hook(Check::new);
    let busy = use_signal(|| false);
    let mut sources = use_signal(|| None::<Result<SourceChoices, String>>);
    use_hook(|| {
        spawn(async move {
            sources.set(Some(app::feature_sources(store).await));
        });
    });
    use_effect(|| focus("ff-title"));
    let got = sources.read().clone();
    let choices = match &got {
        Some(Ok(c)) => c.clone(),
        _ => SourceChoices::default(),
    };
    let vendors: Vec<String> = if choices.vendors.is_empty() {
        vec![DEFAULT_SOURCE.to_string()]
    } else {
        choices.vendors.clone()
    };
    // Nothing picked, or a pick the answer no longer has: the first vendor.
    let picked = source.read().clone();
    let vendor = if vendors.contains(&picked) {
        picked
    } else {
        vendors[0].clone()
    };
    let repos = choices.repos.get(&vendor).cloned().unwrap_or_default();
    let source_hint = match &got {
        None => "Reading the team's sources.".to_string(),
        Some(Err(why)) => {
            format!("Could not read the team's sources ({why}). GitHub is the default.")
        }
        Some(Ok(c)) if c.vendors.is_empty() => {
            "No source is connected yet, so GitHub, the default, is used.".into()
        }
        Some(Ok(_)) => "The repo is read through this source.".into(),
    };
    let (spec_hint, spec_placeholder) = match *spec.read() {
        SpecStart::New => (
            "Its path in the repo. The Spec tab opens on the template, and your first save opens the pull request that adds the file.".to_string(),
            suggested_spec_path(&title.read()),
        ),
        _ => (
            "Its path in the repo, like docs/design/retention.md. The Spec tab opens on it once ingest has read it.".to_string(),
            "docs/design/NAME.md".to_string(),
        ),
    };
    let submit = {
        let vendor = vendor.clone();
        move |e: FormEvent| {
            e.prevent_default();
            if *busy.peek() {
                return;
            }
            let f = NewFeatureForm {
                title: title.peek().clone(),
                source: vendor.clone(),
                repo: repo.peek().clone(),
                owner: owner.peek().clone(),
                upstream: upstream.peek().clone(),
                items: items.peek().clone(),
                depth: depth.peek().clone(),
                spec: *spec.peek(),
                spec_path: spec_path.peek().clone(),
            };
            let r = match new_feature_request(&f, Some(&request_key)) {
                Ok(r) => r,
                Err(i) => return check.invalid(i),
            };
            let path = match new_spec_path(&f) {
                Ok(p) => p,
                Err(i) => return check.invalid(i),
            };
            check.clear();
            let said = format!("Created {}.", f.title.trim());
            send(store, busy, check, FormField::Title, r, move |body| {
                let Some(id) = created_id(&body) else {
                    store.feature_said.set(said);
                    return close(store);
                };
                let Some(path) = path else {
                    // The page says so, and takes the focus.
                    store.feature_said.set(said);
                    app::open_feature(store, Some(id));
                    focus("feature-name");
                    return;
                };
                // The spec is linked, then opened on its own tab. The feature is made either
                // way, so a refusal here is said on its page rather than in the form.
                let reqs = new_spec_requests(&id, &f, &path);
                spawn(async move {
                    let mut why = None;
                    for r in reqs {
                        if let Err((w, _)) = app::feature_send(store, r).await {
                            why = Some(w);
                            break;
                        }
                    }
                    app::open_feature(store, Some(id));
                    match why {
                        None => {
                            store
                                .feature_said
                                .set(format!("{said} Its spec is {path}."));
                            app::set_graph(
                                store,
                                crate::logic::feature_graph::GraphView {
                                    tab: crate::logic::feature_graph::FeatureTab::Spec,
                                    ..Default::default()
                                },
                            );
                        }
                        Some(w) => {
                            store.feature_said.set(format!(
                                "{said} The spec could not be linked ({w}). Link it from the Spec tab."
                            ));
                            focus("feature-name");
                        }
                    }
                });
            });
        }
    };
    rsx! {
        Shell { title: "New feature".to_string(), labelled: "feature-new-title", described: "feature-new-lead", wide: false,
            form { class: "feature-dialog-form", novalidate: true, onsubmit: submit,
                p { id: "feature-new-lead", class: "note",
                    "A feature holds one spec, its decisions and the work under it."
                }
                Field { field: FormField::Title, label: "Title", hint: format!("At most {FORM_TITLE} bytes."), required: true,
                    Text { field: FormField::Title, value: title, check, required: true, maxlength: FORM_TITLE }
                }
                Field { field: FormField::Source, label: "Source", hint: source_hint, required: true,
                    select {
                        id: input_id(FormField::Source),
                        class: "field-select",
                        "aria-required": "true",
                        "aria-describedby": check.described(FormField::Source),
                        "aria-invalid": check.marked(FormField::Source),
                        value: "{vendor}",
                        onchange: move |e| {
                            check.edited(FormField::Source);
                            source.set(e.value());
                        },
                        for v in vendors.iter() {
                            option { key: "{v}", value: "{v}", selected: *v == vendor, "{v}" }
                        }
                    }
                }
                Field { field: FormField::Repo, label: "Repo", hint: "Where the work lands, as OWNER/NAME.", required: true,
                    Text { field: FormField::Repo, value: repo, check, required: true, placeholder: "OWNER/NAME", list: "ff-repos" }
                }
                datalist { id: "ff-repos",
                    for r in repos {
                        option { key: "{r}", value: "{r}" }
                    }
                }
                fieldset { class: "field choices",
                    legend { class: "field-label", "Spec" }
                    for s in SpecStart::ALL {
                        label { key: "{s.key()}", class: "choice",
                            input {
                                r#type: "radio",
                                name: "ff-spec",
                                id: "ff-spec-{s.key()}",
                                value: s.key(),
                                checked: *spec.read() == s,
                                onchange: move |_| spec.set(s),
                            }
                            " {s.label()}"
                        }
                    }
                }
                if *spec.read() != SpecStart::Later {
                    Field { field: FormField::Path, label: "Spec file", hint: spec_hint, required: *spec.read() == SpecStart::Existing,
                        Text { field: FormField::Path, value: spec_path, check, required: *spec.read() == SpecStart::Existing, placeholder: spec_placeholder, maxlength: 256usize }
                    }
                }
                Field { field: FormField::Owner, label: "Owner", hint: "A person of the team. It is you unless you change it.", required: true,
                    Text { field: FormField::Owner, value: owner, check, required: true, list: "ff-people" }
                }
                datalist { id: "ff-people",
                    for p in people {
                        option { key: "{p}", value: "{p}" }
                    }
                }
                Field { field: FormField::Upstream, label: "Upstream issue", hint: "The issue the feature tracks, as its id. Leave empty if there is none.", required: false,
                    Text { field: FormField::Upstream, value: upstream, check, required: false }
                }
                div { class: "field-pair",
                    Field { field: FormField::Items, label: "Items", hint: format!("Most work items under it, 1 to {FORM_ITEMS}. Empty means {DEFAULT_ITEMS}."), required: false,
                        Text { field: FormField::Items, value: items, check, required: false, numeric: true }
                    }
                    Field { field: FormField::Depth, label: "Depth", hint: format!("Most levels of work under it, 1 to {FORM_DEPTH}. Empty means {DEFAULT_DEPTH}."), required: false,
                        Text { field: FormField::Depth, value: depth, check, required: false, numeric: true }
                    }
                }
                Foot { check, label: "Create feature", busy: *busy.read() }
            }
        }
    }
}

/// Link spec, Change owner or Raise budget on `page`.
#[component]
pub(super) fn Edit(page: FeaturePage, kind: EditKind) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let people = use_hook(|| app::known_people(store));
    let repo = use_signal(|| {
        page.spec
            .as_ref()
            .map(|s| s.repo.clone())
            .or_else(|| page.repo.clone())
            .unwrap_or_default()
    });
    let path = use_signal(|| {
        page.spec
            .as_ref()
            .map(|s| s.path.clone())
            .unwrap_or_default()
    });
    let owner = use_signal(|| page.owner.clone());
    let items = use_signal(String::new);
    let depth = use_signal(String::new);
    let check = use_hook(Check::new);
    let busy = use_signal(|| false);
    let first = match kind {
        EditKind::LinkSpec => FormField::Repo,
        EditKind::Owner => FormField::Owner,
        EditKind::Budget => FormField::Items,
    };
    use_effect(move || focus(input_id(first)));
    let (heading, lead, label) = match kind {
        EditKind::LinkSpec => (
            "Link the spec file",
            "The file in the repo that holds the feature\u{2019}s spec. Publishing a commit needs it.".to_string(),
            "Link spec",
        ),
        EditKind::Owner => (
            "Change the owner",
            "The owner may decide, close and reopen the feature. They must be a person of the team.".to_string(),
            "Change owner",
        ),
        EditKind::Budget => (
            "Raise the work budget",
            format!(
                "The budget only goes up, to at most {FORM_ITEMS} items and depth {FORM_DEPTH}. Fill in one or both."
            ),
            "Raise budget",
        ),
    };
    let feature = page.id.clone();
    let vendor = page
        .source
        .clone()
        .unwrap_or_else(|| DEFAULT_SOURCE.to_string());
    let current = page.owner.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *busy.peek() {
            return;
        }
        let (built, done) = match kind {
            EditKind::LinkSpec => (
                link_spec_request(&feature, &vendor, &repo.peek(), &path.peek()),
                "Linked the spec.".to_string(),
            ),
            EditKind::Owner => (
                owner_request(&feature, &owner.peek(), &current),
                format!("The owner is now {}.", owner.peek().trim()),
            ),
            EditKind::Budget => (
                budget_request(&feature, &items.peek(), &depth.peek()),
                "Raised the budget.".to_string(),
            ),
        };
        let r = match built {
            Ok(r) => r,
            Err(i) => return check.invalid(i),
        };
        check.clear();
        let feature = feature.clone();
        send(store, busy, check, first, r, move |_| {
            said.set(done);
            close(store);
            // The record comes on the log; the tracker's read follows so the buttons are current.
            if let Some(person) = app::signed_in(store)
                && let Some(page) = app::feature_page(store, &feature)
            {
                app::reread_viewer(store, app::viewer_key(&person, &page), feature);
            }
        });
    };
    rsx! {
        Shell { title: heading.to_string(), labelled: "feature-edit-title", described: "feature-edit-lead", wide: false,
            form { class: "feature-dialog-form", novalidate: true, onsubmit: submit,
                p { id: "feature-edit-lead", class: "note", "{lead}" }
                match kind {
                    EditKind::LinkSpec => rsx! {
                        Field { field: FormField::Repo, label: "Repo", hint: "The repo that holds the file, as OWNER/NAME.", required: true,
                            Text { field: FormField::Repo, value: repo, check, required: true, placeholder: "OWNER/NAME" }
                        }
                        Field { field: FormField::Path, label: "Path", hint: "The file\u{2019}s path inside the repo.", required: true,
                            Text { field: FormField::Path, value: path, check, required: true, placeholder: "docs/design/feature.md" }
                        }
                    },
                    EditKind::Owner => rsx! {
                        Field { field: FormField::Owner, label: "New owner", hint: format!("Now {}.", page.owner), required: true,
                            Text { field: FormField::Owner, value: owner, check, required: true, list: "ff-people" }
                        }
                        datalist { id: "ff-people",
                            for p in people {
                                option { key: "{p}", value: "{p}" }
                            }
                        }
                    },
                    EditKind::Budget => rsx! {
                        div { class: "field-pair",
                            Field { field: FormField::Items, label: "Items", hint: format!("A new most, up to {FORM_ITEMS}."), required: false,
                                Text { field: FormField::Items, value: items, check, required: false, numeric: true }
                            }
                            Field { field: FormField::Depth, label: "Depth", hint: format!("A new most levels, up to {FORM_DEPTH}."), required: false,
                                Text { field: FormField::Depth, value: depth, check, required: false, numeric: true }
                            }
                        }
                    },
                }
                Foot { check, label: label.to_string(), busy: *busy.read() }
            }
        }
    }
}
