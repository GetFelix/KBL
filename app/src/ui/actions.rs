//! The open item's actions in the panel, and the activity line that says what the last writes
//! did, and the bar of bulk actions for the marked rows. From the TypeScript page's `item-actions.ts`
//! and `bulk-bar.ts`. What a
//! write sends and when it is allowed lives in `logic::writes`; this module lays it out.

use dioxus::prelude::*;

use crate::app::{self, Auth, ConfirmKind, Store, WriteDialog};
use crate::logic::writes::{
    WriteArgs, WriteKind, WriteStatus, answer_error, can, can_assign, can_set_needs, can_steer,
    can_take_after_limit, can_undo, check_answer, check_fix_note, check_steer, held_attempt,
    latest_for, needs_of, pending, pending_text, shown_tier, summary,
};
use crate::model::ItemRow;

/// The tiers a person can pick, with what each means.
pub const TIERS: [(u32, &str); 4] = [
    (0, "0, most urgent"),
    (1, "1"),
    (2, "2"),
    (3, "3, least urgent"),
];

/// A tier field. With no tier it starts on an empty option labelled `none`, never on a tier
/// nobody recorded.
#[component]
pub fn TierSelect(
    id: String,
    current: Option<u32>,
    none: String,
    value: Signal<String>,
) -> Element {
    rsx! {
        select {
            id: "{id}",
            class: "field-select",
            value: "{value}",
            onchange: move |e| value.set(e.value()),
            if current.is_none() {
                option { value: "", selected: value.read().is_empty(), "{none}" }
            }
            for (t, label) in TIERS {
                option { key: "{t}", value: "{t}", selected: *value.read() == t.to_string(), "{label}" }
            }
        }
    }
}

/// The Actions section for `item`.
#[component]
pub fn Actions(item: ItemRow) -> Element {
    let mut store: Store = use_context();
    let now = *store.now.read();
    let auth = store.auth.read().clone();
    let me = match &auth {
        Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
        _ => None,
    };
    let kinds: Vec<WriteKind> = crate::logic::writes::ITEM_KINDS
        .into_iter()
        .filter(|k| can(*k, &item, now))
        .collect();
    let has = |k: WriteKind| kinds.contains(&k);
    let assignable = can_assign(&item);
    let needsable = can_set_needs(&item);
    let limit = can_take_after_limit(&item, me.as_deref());
    let story = store
        .snap
        .read()
        .as_ref()
        .and_then(|s| s.stories.get(&item.id).cloned());
    let steer_at = can_steer(&item)
        .then(|| held_attempt(&item, story.as_ref()))
        .flatten();
    let writes = store.writes.read().clone();
    let busy = pending(&writes, &item.id);
    let last = latest_for(&writes, &item.id).cloned();
    let status = match &last {
        None => String::new(),
        Some(w) => match w.status {
            WriteStatus::Pending => pending_text(w.kind).to_string(),
            WriteStatus::Ok => String::new(),
            s => format!(
                "{}: {}{}",
                if s == WriteStatus::Refused {
                    "The tracker refused it"
                } else {
                    "Not sent"
                },
                w.reason.clone().unwrap_or_default(),
                w.why
                    .as_ref()
                    .map(|y| format!(" ({y})"))
                    .unwrap_or_default()
            ),
        },
    };
    let failed = last
        .as_ref()
        .is_some_and(|w| matches!(w.status, WriteStatus::Refused | WriteStatus::Failed));
    let id = item.id.clone();
    let disabled = busy.then_some("true");
    let shown = shown_tier(&item);
    let mut tier = use_signal(|| shown.map(|t| t.to_string()).unwrap_or_default());
    // A live record that changes the tier moves the field to it.
    use_effect(use_reactive!(|shown| if let Some(t) = shown {
        tier.set(t.to_string());
    }));
    let mut tier_problem = use_signal(|| false);
    let nothing = kinds.is_empty() && !assignable && !needsable && steer_at.is_none();

    let body = if nothing {
        rsx! { p { class: "muted", "Nothing to do here: the item is closed." } }
    } else if me.is_none() {
        let why = match &auth {
            Auth::Refused(r) => format!("Sign in again: {r}"),
            _ => "Sign in to the tracker to act on this item.".to_string(),
        };
        rsx! {
            p { class: "muted", "{why}" }
            div { class: "btns",
                button { r#type: "button", class: "btn", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
            }
        }
    } else {
        let admitted = item.admitted_by.clone().unwrap_or_default();
        let needs_label = if needs_of(&item).is_empty() {
            "Set needs\u{2026}"
        } else {
            "Change needs\u{2026}"
        };
        let question = item.question.unwrap_or(-1.0);
        rsx! {
            if has(WriteKind::Unadmit) {
                div { class: "action-row",
                    button {
                        r#type: "button",
                        class: "btn",
                        "aria-disabled": disabled,
                        title: "Admitted by policy {admitted}. Put it back in Triage for a person to decide; the policy will not accept it again",
                        onclick: { let id = id.clone(); move |_| send(store, &id, WriteArgs::Unadmit) },
                        "Take back the policy acceptance"
                    }
                }
            }
            if has(WriteKind::Block) || has(WriteKind::LiftBlock) {
                div { class: "action-row",
                    if has(WriteKind::Block) {
                        button {
                            r#type: "button",
                            class: "btn primary",
                            "aria-disabled": disabled,
                            title: "Keep agents off it until a date or until the block is lifted, and take it out of Needs you",
                            onclick: { let id = id.clone(); move |_| if !pending(&store.writes.peek(), &id) {
                                app::open_dialog(store, WriteDialog::Block(id.clone()));
                            } },
                            "Block until\u{2026}"
                        }
                    }
                    if has(WriteKind::LiftBlock) {
                        button {
                            r#type: "button",
                            class: "btn",
                            "aria-disabled": disabled,
                            title: "Let agents claim it again",
                            onclick: { let id = id.clone(); move |_| send(store, &id, WriteArgs::LiftBlock) },
                            "Lift block"
                        }
                    }
                }
            }
            if has(WriteKind::Accept) || has(WriteKind::Reject) || has(WriteKind::Close) || has(WriteKind::Flag) || has(WriteKind::Unflag) {
                div { class: "action-row",
                    if has(WriteKind::Accept) {
                        button { r#type: "button", class: "btn primary", "aria-disabled": disabled,
                            onclick: { let id = id.clone(); move |_| ask(store, &id, ConfirmKind::Accept) },
                            "Accept\u{2026}"
                        }
                    }
                    if has(WriteKind::Reject) {
                        button { r#type: "button", class: "btn danger-line", "aria-disabled": disabled,
                            onclick: { let id = id.clone(); move |_| ask(store, &id, ConfirmKind::Reject) },
                            "Reject\u{2026}"
                        }
                    }
                    if has(WriteKind::Close) {
                        button { r#type: "button", class: "btn danger-line", "aria-disabled": disabled,
                            onclick: { let id = id.clone(); move |_| ask(store, &id, ConfirmKind::Close) },
                            "Close\u{2026}"
                        }
                    }
                    if has(WriteKind::Flag) {
                        button { r#type: "button", class: "btn", "aria-disabled": disabled,
                            title: "Move it to Needs you and keep agents off it",
                            onclick: { let id = id.clone(); move |_| send(store, &id, WriteArgs::Flag) },
                            "Flag for a person"
                        }
                    }
                    if has(WriteKind::Unflag) {
                        button { r#type: "button", class: "btn", "aria-disabled": disabled,
                            title: "Take it out of Needs you",
                            onclick: { let id = id.clone(); move |_| if !pending(&store.writes.peek(), &id) {
                                app::flag(store, std::slice::from_ref(&id), false);
                            } },
                            "Unflag"
                        }
                    }
                }
            }
            if assignable {
                div { class: "action-row",
                    if limit {
                        button { r#type: "button", class: "btn primary", "aria-disabled": disabled,
                            title: "Assign it to yourself; no agent will claim it",
                            onclick: { let id = id.clone(); move |_| send(store, &id, WriteArgs::Take) },
                            "Take it yourself"
                        }
                    }
                    button { r#type: "button", class: "btn", "aria-disabled": disabled,
                        title: "Pick who is doing this",
                        onclick: { let id = id.clone(); move |_| if !pending(&store.writes.peek(), &id) {
                            app::assign(store, &id);
                        } },
                        "Assign\u{2026}"
                    }
                }
            }
            if needsable {
                div { class: "action-row",
                    button { r#type: "button", class: "btn", "aria-disabled": disabled,
                        title: "Say what the work needs, such as gpu; only an agent that declares it is handed the item",
                        onclick: { let id = id.clone(); move |_| if !pending(&store.writes.peek(), &id) {
                            app::needs(store, &id);
                        } },
                        "{needs_label}"
                    }
                }
            }
            if has(WriteKind::FixCheck) {
                FixForm {
                    key: "fix-{id}",
                    field: "panel-fix-note",
                    busy,
                    onsend: { let id = id.clone(); move |note| send(store, &id, WriteArgs::FixCheck { note }) },
                }
            }
            if let Some(f) = item.open_fix.clone() {
                OpenFix { fix: f }
            }
            if let Some(attempt) = steer_at {
                SteerForm { key: "{id}-{attempt}", item: id.clone(), attempt, busy }
            }
            if has(WriteKind::Tier) {
                div { class: "action-row",
                    label { r#for: "panel-tier", class: "inline-label", "Tier" }
                    TierSelect { id: "panel-tier", current: shown, none: "No tier recorded", value: tier }
                    button { r#type: "button", class: "btn", "aria-disabled": disabled,
                        onclick: { let id = id.clone(); move |_| {
                            let v = tier.peek().clone();
                            match v.parse::<u32>() {
                                Ok(t) => {
                                    tier_problem.set(false);
                                    send(store, &id, WriteArgs::Tier { tier: t });
                                }
                                Err(_) => {
                                    tier_problem.set(true);
                                    crate::dom::focus("panel-tier");
                                }
                            }
                        } },
                        "Set tier"
                    }
                }
            }
            if has(WriteKind::Answer) {
                AnswerForm { key: "{id}-{question}", item: item.clone(), busy }
            }
        }
    };
    let status = if *tier_problem.read() && status.is_empty() {
        "Pick a tier first.".to_string()
    } else {
        status
    };
    rsx! {
        section {
            class: "panel-block actions",
            aria_labelledby: "actions-title",
            "aria-busy": busy.then_some("true"),
            h3 { class: "panel-sec", id: "actions-title", tabindex: "-1", "Actions" }
            {body}
            p {
                class: "write-status",
                "data-tone": if failed { Some("bad") } else { None },
                role: "status",
                "{status}"
            }
        }
    }
}

/// Sends a write on `id`, unless one is already in flight: the busy state is shown with
/// aria-disabled, which keeps the focus on the button but does not stop the click.
fn send(store: Store, id: &str, args: WriteArgs) {
    if !pending(&store.writes.peek(), id) {
        app::write(store, vec![id.to_string()], args);
    }
}

/// Asks to confirm a write on `id` that has no undo.
fn ask(store: Store, id: &str, kind: ConfirmKind) {
    if !pending(&store.writes.peek(), id) {
        app::confirm(store, kind, &[id.to_string()]);
    }
}

/// The answer form for an item's open question. Its text stays while live records arrive.
#[component]
fn AnswerForm(item: ItemRow, busy: bool) -> Element {
    let store: Store = use_context();
    let mut text = use_signal(String::new);
    let mut chosen = use_signal(|| None::<String>);
    let mut problem = use_signal(|| None::<&'static str>);
    let options = item.options.clone().unwrap_or_default();
    let question = item.question.map(|q| q as u64);
    let shown = store
        .snap
        .read()
        .as_ref()
        .map(|s| crate::logic::inbox::question_text(&item, &s.questions))
        .unwrap_or_default();
    let sent_error = answer_error(&store.writes.read(), &item.id, question);
    let error = (*problem.read())
        .map(str::to_string)
        .or(sent_error)
        .unwrap_or_default();
    let id = item.id.clone();
    let opts = options.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if pending(&store.writes.peek(), &id) {
            return;
        }
        let Some(q) = question else { return };
        let c = chosen.peek().clone();
        let t = text.peek().clone();
        let p = check_answer(&opts, &t, c.as_deref());
        problem.set(p);
        if p.is_some() {
            crate::dom::focus("answer-text");
            return;
        }
        app::write(
            store,
            vec![id.clone()],
            WriteArgs::Answer {
                question: q,
                text: t,
                chosen: c,
            },
        );
    };
    let default = item.default.clone();
    rsx! {
        form { class: "write-form", aria_labelledby: "answer-title", onsubmit: submit,
            h4 { id: "answer-title", "Answer the question" }
            p { class: "question", "{shown}" }
            if !options.is_empty() {
                fieldset { class: "choices",
                    legend { class: "field-label", "Options" }
                    for (i, o) in options.iter().enumerate() {
                        label { key: "{i}", class: "choice",
                            input {
                                r#type: "radio",
                                name: "answer-choice",
                                value: "{o}",
                                checked: chosen.read().as_deref() == Some(o.as_str()),
                                onchange: {
                                    let o = o.clone();
                                    move |_| chosen.set(Some(o.clone()))
                                },
                            }
                            " {o}"
                            if default.as_deref() == Some(o.as_str()) {
                                span { class: "muted", " (the agent\u{2019}s default)" }
                            }
                        }
                    }
                }
            }
            div { class: "field",
                label { r#for: "answer-text", class: "field-label",
                    if options.is_empty() { "Answer" } else { "Or answer in words instead" }
                }
                textarea {
                    id: "answer-text",
                    rows: "3",
                    "aria-describedby": "answer-help answer-error",
                    "aria-invalid": problem.read().is_some().then_some("true"),
                    value: "{text}",
                    oninput: move |e| text.set(e.value()),
                }
            }
            p { id: "answer-help", class: "muted small", "Sending cannot be undone: the answer starts the work that resumes from it." }
            p { id: "answer-error", class: "field-error", "{error}" }
            div { class: "btns",
                button { r#type: "submit", class: "btn primary", "aria-disabled": busy.then_some("true"), "Send answer" }
            }
        }
    }
}

/// A note to the agent holding `attempt`.
#[component]
fn SteerForm(item: String, attempt: u32, busy: bool) -> Element {
    let store: Store = use_context();
    let mut text = use_signal(String::new);
    let mut problem = use_signal(|| None::<&'static str>);
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if pending(&store.writes.peek(), &item) {
            return;
        }
        let t = text.peek().clone();
        let p = check_steer(&t);
        problem.set(p);
        if p.is_some() {
            crate::dom::focus("steer-text");
            return;
        }
        app::write(
            store,
            vec![item.clone()],
            WriteArgs::Steer { attempt, text: t },
        );
        text.set(String::new());
    };
    rsx! {
        form { class: "write-form", aria_labelledby: "steer-title", onsubmit: submit,
            h4 { id: "steer-title", "Send to the agent" }
            div { class: "field",
                label { r#for: "steer-text", class: "field-label", "Note" }
                textarea {
                    id: "steer-text",
                    rows: "2",
                    "aria-describedby": "steer-help steer-error",
                    "aria-invalid": problem.read().is_some().then_some("true"),
                    value: "{text}",
                    oninput: move |e| text.set(e.value()),
                }
            }
            p { id: "steer-help", class: "muted small", "The agent working this item reads the note on its next step. It cannot be taken back." }
            p { id: "steer-error", class: "field-error", "{problem.read().unwrap_or_default()}" }
            div { class: "btns",
                button { r#type: "submit", class: "btn", "aria-busy": busy.then_some("true"), "Send to agent" }
            }
        }
    }
}

/// Has an agent fix a failed check or a red default branch, with a note for it if the person
/// writes one.
#[component]
pub fn FixForm(field: String, busy: bool, onsend: EventHandler<String>) -> Element {
    let store: Store = use_context();
    let mut text = use_signal(String::new);
    let mut problem = use_signal(|| None::<&'static str>);
    let focus = field.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if busy {
            return;
        }
        let note = text.peek().clone();
        let p = check_fix_note(&note);
        problem.set(p);
        if p.is_some() {
            crate::dom::focus(&focus);
            return;
        }
        onsend.call(note);
    };
    rsx! {
        form { class: "inbox-answer", onsubmit: submit,
            label { r#for: "{field}", class: "inline-label", "Note for the agent (optional)" }
            input {
                id: "{field}",
                r#type: "text",
                class: "inbox-input",
                autocomplete: "off",
                "aria-describedby": "{field}-error",
                "aria-invalid": problem.read().is_some().then_some("true"),
                value: "{text}",
                onfocus: move |_| super::palette::typing(store, true),
                onblur: move |_| super::palette::typing(store, false),
                oninput: move |e| text.set(e.value()),
            }
            button { r#type: "submit", class: "btn small primary", "aria-disabled": busy.then_some("true"), "Have an agent fix this" }
            span { class: "field-error", id: "{field}-error", role: "alert", "{problem.read().unwrap_or_default()}" }
        }
    }
}

/// The fix that is open already, to follow instead of asking for another.
#[component]
pub fn OpenFix(fix: String) -> Element {
    let store: Store = use_context();
    let title = app::item_now(store, &fix).map_or_else(|| fix.clone(), |r| r.title);
    rsx! {
        p { class: "note",
            "A fix is open: "
            button {
                class: "btn small link-like",
                r#type: "button",
                onclick: move |_| app::open_item(store, Some(fix.clone())),
                "{title}"
            }
        }
    }
}

/// The activity line: what the last batch of writes did, with Undo while its tier changes can
/// be taken back, and Dismiss. It stays until dismissed, so nobody has to read a refusal before
/// a timer hides it (WCAG 2.2.1). The region stays in the page while idle: a live region added
/// with its text is often not announced.
#[component]
pub fn WriteLine() -> Element {
    let mut store: Store = use_context();
    let writes = store.writes.read();
    let dismissed = *store.dismissed.read();
    let batch = match writes.last {
        Some(b) if Some(b) != dismissed => writes.last_batch(),
        _ => Vec::new(),
    };
    let line = (!batch.is_empty()).then(|| summary(&batch));
    let items = store
        .snap
        .read()
        .as_ref()
        .map(|s| s.items.clone())
        .unwrap_or_default();
    // Hidden until the change is back on the log, so Undo never answers that it cannot yet.
    let undo = line
        .as_ref()
        .is_some_and(|l| l.undoable > 0 && can_undo(&batch, &items));
    let undo_label = match &line {
        Some(l) if l.undoable > 1 => format!("Undo {} tier changes", l.undoable),
        _ => "Undo".to_string(),
    };
    let last = writes.last;
    rsx! {
        div {
            class: "activity",
            "data-idle": line.is_none().then_some(""),
            "data-tone": line.as_ref().map(|l| l.tone.key()),
            p { class: "activity-text", role: "status",
                "{line.as_ref().map(|l| l.text.clone()).unwrap_or_default()}"
            }
            if undo {
                button { r#type: "button", class: "btn small", onclick: move |_| app::undo_last(store), "{undo_label}" }
            }
            if line.is_some() {
                button { r#type: "button", class: "btn ghost small", onclick: move |_| store.dismissed.set(last), "Dismiss" }
            }
        }
    }
}

/// The bulk actions for the marked rows the list shows. A button for an action none of them
/// takes would only be refused, so it is left out; its label counts the items it acts on.
#[component]
pub fn BulkBar() -> Element {
    let mut store: Store = use_context();
    let look = app::Look::read(store);
    let marked = {
        let snap = store.snap.read();
        let marks = store.marked.read();
        match snap.as_ref() {
            Some(s) if !marks.is_empty() => {
                crate::logic::list::marked_shown(&app::shown(s, &look), &marks)
            }
            _ => Vec::new(),
        }
    };
    let now = *store.now.read();
    let signed = look.viewer.is_some();
    let take = |k: WriteKind| -> Vec<String> {
        marked
            .iter()
            .filter(|i| can(k, i, now))
            .map(|i| i.id.clone())
            .collect()
    };
    let tier_ids = take(WriteKind::Tier);
    let accept = take(WriteKind::Accept);
    let close = take(WriteKind::Close);
    let flag = take(WriteKind::Flag);
    let unflag = take(WriteKind::Unflag);
    // The marked roots in Triage with no triage queued yet: what Let agents triage takes. The
    // tracker checks each again, and refuses an outside author's for agents.
    let queue: Vec<(String, Option<String>)> = marked
        .iter()
        .filter(|i| crate::logic::first_import::triage_eligible(i))
        .map(|i| (i.id.clone(), i.project.clone()))
        .collect();
    let tier = use_signal(|| "2".to_string());
    let mut queuing = use_signal(|| false);
    let mut queued = use_signal(String::new);
    if marked.is_empty() {
        return rsx! {};
    }
    let n = marked.len();
    rsx! {
        section { class: "bulk", aria_label: "Selected items",
            span { class: "bulk-count", "{n} selected" }
            if signed && !tier_ids.is_empty() {
                label { r#for: "bulk-tier", class: "inline-label", "Tier" }
                TierSelect { id: "bulk-tier", current: Some(2), none: "", value: tier }
                button {
                    r#type: "button",
                    class: "btn small",
                    onclick: {
                        let ids = tier_ids.clone();
                        move |_| {
                            if let Ok(t) = tier.peek().parse::<u32>() {
                                app::write(store, ids.clone(), WriteArgs::Tier { tier: t });
                            }
                        }
                    },
                    "Set tier"
                }
            }
            if signed && !queue.is_empty() {
                button {
                    r#type: "button",
                    class: "btn small",
                    "data-bulk-triage": "",
                    disabled: *queuing.read(),
                    title: "Queue a triage and an augment item for each, which agents take. Your decision still accepts the issue.",
                    onclick: {
                        let rows = queue.clone();
                        move |_| {
                            if *queuing.peek() {
                                return;
                            }
                            queuing.set(true);
                            queued.set(format!("Queuing triage for {}...", rows.len()));
                            let rows = rows.clone();
                            spawn(async move {
                                let line = app::queue_triage_for(store, rows).await;
                                queuing.set(false);
                                queued.set(line);
                            });
                        }
                    },
                    "Let agents triage {queue.len()}"
                }
            }
            if signed && !accept.is_empty() {
                button {
                    r#type: "button",
                    class: "btn small",
                    "data-bulk-ready": "",
                    title: "Accept as specified: no triage first. It is published for agents at once.",
                    onclick: {
                        let ids = accept.clone();
                        move |_| app::confirm(store, ConfirmKind::Accept, &ids)
                    },
                    "Ready to fix {accept.len()}\u{2026}"
                }
            }
            if signed && !close.is_empty() {
                button {
                    r#type: "button",
                    class: "btn small danger-line",
                    onclick: {
                        let ids = close.clone();
                        move |_| app::confirm(store, ConfirmKind::Close, &ids)
                    },
                    "Close {close.len()}\u{2026}"
                }
            }
            if signed && !flag.is_empty() {
                button {
                    r#type: "button",
                    class: "btn small",
                    onclick: {
                        let ids = flag.clone();
                        move |_| app::flag(store, &ids, true)
                    },
                    "Flag {flag.len()}"
                }
            }
            if signed && !unflag.is_empty() {
                button {
                    r#type: "button",
                    class: "btn small",
                    onclick: {
                        let ids = unflag.clone();
                        move |_| app::flag(store, &ids, false)
                    },
                    "Unflag {unflag.len()}"
                }
            }
            if !signed {
                button { r#type: "button", class: "btn small", onclick: move |_| store.sign_in_open.set(true), "Sign in to act" }
            }
            button { r#type: "button", class: "btn ghost small", onclick: move |_| app::mark_all(store, false), "Clear selection" }
            p { class: "bulk-note", role: "status", "{queued}" }
        }
    }
}
