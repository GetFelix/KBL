//! The write dialogs: the confirm step before a write that cannot be undone (WCAG 3.3.4: the
//! person reviews what will be written, and can cancel), and the block, assign, needs and redo
//! dialogs. From `dashboard/src/ui/write-dialogs.ts`. Each checks the item again as it is now
//! when it opens and when it sends.

use dioxus::prelude::*;

use crate::app::{self, ConfirmKind, Store, WriteDialog};
use crate::logic::story::redo_point;
use crate::logic::writes::{
    BlockField, CloseWhy, MAX_BLOCK_REASON, Quick, WriteArgs, accept_tier, assign_pick,
    check_block, check_needs, check_person, check_redo, clip_bytes, needs_of, needs_pick,
    redo_block, redo_copy, redo_needs_note, shown_tier, undo_text,
};
use crate::model::ItemRow;
use crate::net;

use super::actions::TierSelect;

/// A list in the confirm shows this many items, then a count of the rest.
const SHOW: usize = 8;

/// The open write dialog, over the page.
#[component]
pub fn WriteDialogs() -> Element {
    let store: Store = use_context();
    let d = store.dialog.read().clone();
    let item = |id: &str| -> Option<ItemRow> {
        store
            .snap
            .read()
            .as_ref()
            .and_then(|s| s.items.iter().find(|i| i.id == id).cloned())
    };
    match d {
        WriteDialog::None => rsx! {},
        WriteDialog::Confirm(kind, ids) => {
            let list: Vec<ItemRow> = ids.iter().filter_map(|id| item(id)).collect();
            rsx! { Confirm { kind, list } }
        }
        WriteDialog::Block(id) => match item(&id) {
            Some(item) => rsx! { Block { item } },
            None => rsx! {},
        },
        WriteDialog::Assign { item: id, agents } => match item(&id) {
            Some(item) => rsx! { Assign { item, agents } },
            None => rsx! {},
        },
        WriteDialog::Needs(id) => match item(&id) {
            Some(item) => rsx! { Needs { item } },
            None => rsx! {},
        },
        WriteDialog::Redo { item: id, pick } => match item(&id) {
            Some(item) => rsx! { Redo { item, pick } },
            None => rsx! {},
        },
    }
}

fn close(mut store: Store) {
    store.dialog.set(WriteDialog::None);
    store.focus_rows.set(store.open.peek().is_none());
}

fn focus(id: &str) {
    document::eval(&format!(
        "setTimeout(() => document.getElementById('{id}')?.focus(), 0)"
    ));
}

/// The scrim and the dialog box. Escape and a press outside close it.
#[component]
fn Shell(title: String, labelled: String, described: Option<String>, children: Element) -> Element {
    let store: Store = use_context();
    rsx! {
        div { class: "scrim", onclick: move |_| close(store) }
        div {
            class: "dialog surface",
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
            h2 { id: "{labelled}", class: "title", "{title}" }
            {children}
        }
    }
}

struct Copy {
    title: fn(&str) -> String,
    does: &'static str,
    send: &'static str,
    class: &'static str,
}

fn copy(kind: ConfirmKind) -> Copy {
    match kind {
        ConfirmKind::Accept => Copy {
            title: |n| format!("Accept {n}?"),
            does: "Accepted work is published for agents to claim at the tier you pick.",
            send: "Accept",
            class: "btn primary",
        },
        ConfirmKind::Reject => Copy {
            title: |n| format!("Reject {n}?"),
            does: "The proposal is rejected and no agent works on it.",
            send: "Reject",
            class: "btn danger",
        },
        ConfirmKind::Close => Copy {
            title: |n| format!("Close {n}?"),
            does: "The item is closed and its open children are cancelled.",
            send: "Close",
            class: "btn danger",
        },
        ConfirmKind::Unflag => Copy {
            title: |n| format!("Unflag {n}?"),
            does: "An agent released work here to wait on something. Unflagging puts it back in Ready, and an agent will pick it up again.",
            send: "Unflag",
            class: "btn primary",
        },
    }
}

/// The confirm step. The first field, or Cancel, has the focus, never the send button, so a
/// stray Enter cannot send a write that has no undo.
#[component]
fn Confirm(kind: ConfirmKind, list: Vec<ItemRow>) -> Element {
    let store: Store = use_context();
    let c = copy(kind);
    let name = match list.as_slice() {
        [one] => one.id.clone(),
        _ => format!("{} items", list.len()),
    };
    // Several proposals may carry different tiers; by default each keeps its own.
    let (current, none) = match list.as_slice() {
        [one] => (shown_tier(one), "None recorded: the fold uses 2"),
        _ => (None, "Keep each item\u{2019}s tier"),
    };
    let tier = use_signal(|| current.map(|t| t.to_string()).unwrap_or_default());
    let mut why = use_signal(|| CloseWhy::Dismissed.key().to_string());
    let note = match kind {
        ConfirmKind::Unflag => {
            "If what it waits on has not changed, the next agent will meet the same blocker."
                .to_string()
        }
        k => format!(
            "This cannot be undone. {}",
            undo_text(k.kind()).unwrap_or_default()
        ),
    };
    let ids: Vec<String> = list.iter().map(|i| i.id.clone()).collect();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        close(store);
        let args = match kind {
            // A tier shown in the confirm is sent as shown; the fold's own pick applies only
            // when none was shown.
            ConfirmKind::Accept => WriteArgs::Accept {
                tier: accept_tier(&tier.peek()),
            },
            ConfirmKind::Close => WriteArgs::Close {
                why: CloseWhy::from_key(&why.peek()),
            },
            ConfirmKind::Reject => WriteArgs::Reject,
            ConfirmKind::Unflag => WriteArgs::Unflag,
        };
        app::write(store, ids.clone(), args);
    };
    let first = match kind {
        ConfirmKind::Accept => "confirm-tier",
        ConfirmKind::Close => "confirm-why",
        _ => "confirm-cancel",
    };
    use_effect(move || focus(first));
    let more = list.len().saturating_sub(SHOW);
    if list.is_empty() {
        // Nothing the confirm was for takes this write now: someone acted first.
        return rsx! {
            Shell { title: "Nothing to {c.send.to_lowercase()}", labelled: "confirm-title",
                p { role: "alert", "The items changed since this was asked, and none of them takes it now. Nothing was sent." }
                div { class: "btns end",
                    button { id: "confirm-cancel", r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Close" }
                }
            }
        };
    }
    rsx! {
        Shell { title: (c.title)(&name), labelled: "confirm-title", described: "confirm-does confirm-undo",
            form { onsubmit: submit,
                if list.len() > 1 {
                    ul { class: "confirm-items",
                        for i in list.iter().take(SHOW) {
                            li { key: "{i.id}", span { class: "mono", "{i.id}" } " {i.title}" }
                        }
                        if more > 0 {
                            li { class: "muted", "and {more} more" }
                        }
                    }
                } else {
                    p { class: "muted", "{list[0].title}" }
                }
                p { id: "confirm-does", "{c.does}" }
                if kind == ConfirmKind::Accept {
                    div { class: "field",
                        label { r#for: "confirm-tier", class: "field-label", "Tier" }
                        TierSelect { id: "confirm-tier", current, none, value: tier }
                    }
                }
                if kind == ConfirmKind::Close {
                    div { class: "field",
                        label { r#for: "confirm-why", class: "field-label", "Why" }
                        select {
                            id: "confirm-why",
                            class: "field-select",
                            onchange: move |e| why.set(e.value()),
                            for w in CloseWhy::ALL {
                                option { key: "{w.key()}", value: w.key(), selected: *why.read() == w.key(), "{w.label()}" }
                            }
                        }
                    }
                }
                p { id: "confirm-undo", class: "muted small", "{note}" }
                div { class: "btns end",
                    button { id: "confirm-cancel", r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    button { r#type: "submit", class: c.class, "{c.send}" }
                }
            }
        }
    }
}

/// Blocks an item an agent released to wait on something outside, then unflags it, so it
/// leaves Needs you and no agent is handed it until the date or until a person lifts the block.
#[component]
fn Block(item: ItemRow) -> Element {
    let store: Store = use_context();
    let mut resource = use_signal(String::new);
    let mut until = use_signal(String::new);
    let start = item
        .wait
        .as_ref()
        .and_then(|w| w.reason.as_deref())
        .map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let mut reason = use_signal(|| clip_bytes(&start, MAX_BLOCK_REASON));
    let mut problem = use_signal(|| None::<(BlockField, String)>);
    let id = item.id.clone();
    use_effect(|| focus("block-resource"));
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let args = check_block(
            &reason.peek(),
            &resource.peek(),
            &until.peek(),
            net::now_ms(),
            net::day_start_ms,
        );
        match args {
            Err(p) => {
                focus(match p.0 {
                    BlockField::Resource => "block-resource",
                    BlockField::Until => "block-until",
                    BlockField::Reason => "block-reason",
                });
                problem.set(Some(p));
            }
            Ok(args) => {
                close(store);
                app::write(store, vec![id.clone()], args);
            }
        }
    };
    let bad = |f: BlockField| {
        problem
            .read()
            .as_ref()
            .is_some_and(|p| p.0 == f)
            .then_some("true")
    };
    rsx! {
        Shell { title: "Block {item.id}", labelled: "block-title",
            form { onsubmit: submit, novalidate: true,
                p { class: "muted", "{item.title}" }
                p { id: "block-does", "It leaves Needs you and no agent is handed it while the block holds. Name what it waits on, pick the date it ends, or both. Without a date it holds until someone lifts it." }
                div { class: "field",
                    label { r#for: "block-resource", class: "field-label", "Waits on (a resource name, such as felix-0.8)" }
                    input { id: "block-resource", r#type: "text", autocomplete: "off", spellcheck: "false",
                        "aria-describedby": "block-does block-error", "aria-invalid": bad(BlockField::Resource),
                        value: "{resource}", oninput: move |e| resource.set(e.value()) }
                }
                div { class: "field",
                    label { r#for: "block-until", class: "field-label", "Until (agents can claim it from the start of this day)" }
                    input { id: "block-until", r#type: "date", autocomplete: "off",
                        "aria-describedby": "block-does block-error", "aria-invalid": bad(BlockField::Until),
                        value: "{until}", oninput: move |e| until.set(e.value()) }
                }
                div { class: "field",
                    label { r#for: "block-reason", class: "field-label", "Reason" }
                    input { id: "block-reason", r#type: "text", autocomplete: "off", "aria-required": "true",
                        "aria-describedby": "block-does block-error", "aria-invalid": bad(BlockField::Reason),
                        value: "{reason}", oninput: move |e| reason.set(e.value()) }
                }
                p { id: "block-error", class: "field-error", role: "alert",
                    "{problem.read().as_ref().map(|p| p.1.clone()).unwrap_or_default()}"
                }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    button { r#type: "submit", class: "btn primary", "Block" }
                }
            }
        }
    }
}

/// The assign picker: me, an agent of the team, someone by name, or nobody. The names offered
/// are people the log already shows as assignees.
#[component]
fn Assign(item: ItemRow, agents: Option<Vec<String>>) -> Element {
    let store: Store = use_context();
    let me = app::signed_in(store).unwrap_or_default();
    let now = item.assignee_person().map(str::to_string);
    let now_agent = item.assignee_agent().map(str::to_string);
    let mut name = use_signal(String::new);
    let mut problem = use_signal(|| None::<&'static str>);
    let others: Vec<String> = {
        let snap = store.snap.read();
        let mut n: Vec<String> = snap
            .as_ref()
            .map(|s| {
                s.items
                    .iter()
                    .filter_map(|i| i.assignee_person().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        n.sort();
        n.dedup();
        n.retain(|x| *x != me);
        n
    };
    let id = item.id.clone();
    let pick = {
        let id = id.clone();
        move |args: Option<WriteArgs>| {
            if let Some(args) = args {
                close(store);
                app::write(store, vec![id.clone()], args);
            }
        }
    };
    use_effect(|| focus("assign-me"));
    let whose = match (&now, &now_agent) {
        (Some(p), _) => format!("{} (now {p})", item.title),
        (None, Some(a)) => format!("{} (now agent {a})", item.title),
        _ => format!("{} (nobody yet)", item.title),
    };
    let (p1, p2, p3, p4) = (pick.clone(), pick.clone(), pick.clone(), pick);
    let (me1, now1, now2, agent1) = (me.clone(), now.clone(), now.clone(), now_agent.clone());
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let n = name.peek().clone();
        let p = check_person(&n);
        problem.set(p);
        if p.is_some() {
            return focus("assign-name");
        }
        p4(Some(WriteArgs::Reassign {
            to: Some(n.trim().to_string()),
            agent: false,
        }));
    };
    rsx! {
        Shell { title: "Assign {item.id}", labelled: "assign-title",
            form { onsubmit: submit,
                p { class: "muted", "{whose}" }
                div { class: "action-row",
                    button {
                        id: "assign-me",
                        r#type: "button",
                        class: "btn primary",
                        "aria-disabled": (now.as_deref() == Some(me.as_str())).then_some("true"),
                        onclick: move |_| p1(assign_pick(now1.as_deref(), &me1, Quick::Me)),
                        "Me ({me})"
                    }
                    button {
                        r#type: "button",
                        class: "btn",
                        "aria-disabled": (now.is_none() && now_agent.is_none()).then_some("true"),
                        onclick: move |_| p2(if agent1.is_none() {
                            assign_pick(now2.as_deref(), &app::signed_in(store).unwrap_or_default(), Quick::Nobody)
                        } else {
                            Some(WriteArgs::Reassign { to: None, agent: false })
                        }),
                        "Nobody"
                    }
                }
                match agents {
                    None => rsx! {
                        p { id: "assign-agents", class: "field-label", "An agent" }
                        p { class: "muted small", "Loading agents\u{2026}" }
                    },
                    Some(list) if list.is_empty() => rsx! {},
                    Some(list) => rsx! {
                        p { id: "assign-agents", class: "field-label", "An agent" }
                        div { class: "action-row", role: "group", "aria-labelledby": "assign-agents",
                            for a in list {
                                button {
                                    key: "{a}",
                                    r#type: "button",
                                    class: "btn",
                                    "aria-disabled": (now_agent.as_deref() == Some(a.as_str())).then_some("true"),
                                    onclick: {
                                        let p = p3.clone();
                                        let a = a.clone();
                                        let same = now_agent.as_deref() == Some(a.as_str());
                                        move |_| if !same {
                                            p(Some(WriteArgs::Reassign { to: Some(a.clone()), agent: true }));
                                        }
                                    },
                                    "{a}"
                                }
                            }
                        }
                    },
                }
                div { class: "field",
                    label { r#for: "assign-name", class: "field-label", "Someone else, by name" }
                    input { id: "assign-name", r#type: "text", list: "assign-names", autocomplete: "off", spellcheck: "false",
                        "aria-describedby": "assign-error", "aria-invalid": problem.read().is_some().then_some("true"),
                        value: "{name}", oninput: move |e| name.set(e.value()) }
                    datalist { id: "assign-names",
                        for n in others {
                            option { key: "{n}", value: "{n}" }
                        }
                    }
                }
                p { class: "muted small", "An item assigned to a person shows only in their queue, and no agent claims it. One assigned to an agent goes to that agent only." }
                p { id: "assign-error", class: "field-error", "{problem.read().unwrap_or_default()}" }
                div { class: "btns end",
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    button { r#type: "submit", class: "btn", "Assign" }
                }
            }
        }
    }
}

/// What the item's work needs, as words. Saving an empty field clears them. The needs the log
/// already shows are offered as suggestions; the tracker refuses a need outside the team's
/// vocabulary and the refusal is shown with the write.
#[component]
fn Needs(item: ItemRow) -> Element {
    let store: Store = use_context();
    let now = needs_of(&item);
    let mut text = use_signal(|| now.join(", "));
    let mut problem = use_signal(|| None::<String>);
    let known: Vec<String> = {
        let snap = store.snap.read();
        let mut k: Vec<String> = snap
            .as_ref()
            .map(|s| s.items.iter().flat_map(needs_of).collect())
            .unwrap_or_default();
        k.sort();
        k.dedup();
        k
    };
    let id = item.id.clone();
    use_effect(|| focus("needs-text"));
    let mut apply = {
        let now = now.clone();
        move |t: String| {
            if let Some(p) = check_needs(&t) {
                problem.set(Some(p));
                return focus("needs-text");
            }
            match needs_pick(&now, &t) {
                None => {
                    problem.set(Some("That is what it needs already.".into()));
                    focus("needs-text");
                }
                Some(args) => {
                    close(store);
                    app::write(store, vec![id.clone()], args);
                }
            }
        }
    };
    let mut clear = apply.clone();
    let whose = if now.is_empty() {
        format!("{} (needs nothing yet)", item.title)
    } else {
        format!("{} (needs {})", item.title, now.join(", "))
    };
    rsx! {
        Shell { title: "What {item.id} needs", labelled: "needs-title",
            form {
                onsubmit: move |e: FormEvent| {
                    e.prevent_default();
                    apply(text.peek().clone());
                },
                p { class: "muted", "{whose}" }
                div { class: "field",
                    label { r#for: "needs-text", class: "field-label", "Needs, separated by commas" }
                    input { id: "needs-text", r#type: "text", list: "needs-known", autocomplete: "off", spellcheck: "false",
                        "aria-describedby": "needs-help needs-error", "aria-invalid": problem.read().is_some().then_some("true"),
                        value: "{text}", oninput: move |e| text.set(e.value()) }
                    datalist { id: "needs-known",
                        for n in known {
                            option { key: "{n}", value: "{n}" }
                        }
                    }
                }
                p { id: "needs-help", class: "muted small", "Only an agent that declares every one of these is handed the item and its fix, test and resume work. A list you set replaces what triage or an intake rule recorded." }
                p { id: "needs-error", class: "field-error", "{problem.read().clone().unwrap_or_default()}" }
                div { class: "btns end",
                    button {
                        r#type: "button",
                        class: "btn danger",
                        "aria-disabled": now.is_empty().then_some("true"),
                        onclick: move |_| if !now.is_empty() { clear(String::new()) },
                        "Clear needs"
                    }
                    span { class: "spacer" }
                    button { r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    button { r#type: "submit", class: "btn", "Set needs" }
                }
            }
        }
    }
}

/// The redo confirm: names the decision it branches from, says what happens and what it costs,
/// and takes a note, required while a check is red. When the redo is not possible now it only
/// says why.
#[component]
fn Redo(item: ItemRow, pick: Option<f64>) -> Element {
    let store: Store = use_context();
    let story = store
        .snap
        .read()
        .as_ref()
        .and_then(|s| s.stories.get(&item.id).cloned());
    let point = redo_point(story.as_ref(), pick);
    let blocked = point
        .as_ref()
        .ok()
        .and_then(|d| redo_block(&item, story.as_ref(), d.attempt));
    let mut note = use_signal(String::new);
    let mut problem = use_signal(|| None::<&'static str>);
    let needs_note = redo_needs_note(&item);
    let ok = point.is_ok() && blocked.is_none();
    use_effect(move || focus(if ok { "redo-note" } else { "redo-cancel" }));
    let d = match (point, blocked) {
        (Ok(d), None) => d,
        (Err(why), _) => return cannot(store, &item.id, why),
        (_, Some(why)) => return cannot(store, &item.id, why.to_string()),
    };
    let c = redo_copy(&item, &d);
    let id = item.id.clone();
    let (attempt, at) = (d.attempt, d.offset as u64);
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let n = note.peek().clone();
        let p = check_redo(&n, needs_note);
        problem.set(p);
        if p.is_some() {
            return focus("redo-note");
        }
        close(store);
        app::write(
            store,
            vec![id.clone()],
            WriteArgs::Redo {
                from_attempt: attempt,
                at,
                note: n,
            },
        );
    };
    rsx! {
        Shell { title: c.title, labelled: "redo-title",
            form { onsubmit: submit,
                p { class: "muted", "{item.title}" }
                p { id: "redo-does", "{c.does}" }
                p { id: "redo-budget", "{c.budget}" }
                div { class: "field",
                    label { r#for: "redo-note", class: "field-label",
                        if needs_note { "Note (required)" } else { "Note (optional)" }
                    }
                    textarea { id: "redo-note", rows: "3",
                        "aria-describedby": "redo-note-help redo-error",
                        "aria-required": if needs_note { "true" } else { "false" },
                        "aria-invalid": problem.read().is_some().then_some("true"),
                        value: "{note}", oninput: move |e| note.set(e.value()) }
                }
                p { id: "redo-note-help", class: "muted small",
                    if needs_note {
                        "A check failed on the pull request. Say what the new attempt should do differently; it reads this note first."
                    } else {
                        "The new attempt reads this note first. It is saved on the item as your note."
                    }
                }
                p { id: "redo-error", class: "field-error", role: "alert", "{problem.read().unwrap_or_default()}" }
                p { class: "muted small", "This cannot be undone." }
                div { class: "btns end",
                    button { id: "redo-cancel", r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Cancel" }
                    button { r#type: "submit", class: "btn primary", "Start redo" }
                }
            }
        }
    }
}

fn cannot(store: Store, id: &str, why: String) -> Element {
    rsx! {
        Shell { title: "Cannot redo {id} now", labelled: "redo-title",
            p { id: "redo-does", role: "alert", "{why}" }
            div { class: "btns end",
                button { id: "redo-cancel", r#type: "button", class: "btn ghost", onclick: move |_| close(store), "Close" }
            }
        }
    }
}
