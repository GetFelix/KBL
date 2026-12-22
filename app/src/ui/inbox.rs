//! Needs you: the kinds to pick from, the strip under each row that answers, accepts or
//! decides without opening the panel, and the answers on their way to a worker. From
//! the TypeScript page's `inbox-actions.ts` and `inbox-extras.ts`. The writes are the panel's own:
//! the same routes, the same token, the same refusals.

use dioxus::prelude::*;

use super::actions::{FixForm, TierSelect};
use crate::app::{self, ConfirmKind, Store, WriteDialog};
use crate::logic::advice::{
    advice_changed, advice_text, can_advise, check_advice, parse_deps, parse_split,
};
use crate::logic::decisions::{answered_rows, answered_status, decision_facts, facts_line};
use crate::logic::handoff::check_tries;
use crate::logic::header::waiting_elsewhere;
use crate::logic::inbox::{InboxKind, inbox_kind, kind_counts, question_text};
use crate::logic::views::{View, encode_item};
use crate::logic::writes::{
    WriteArgs, WriteKind, already_answered, answer_error, can, check_answer, pending, shown_tier,
};
use crate::model::ItemRow;
use crate::net;

/// Everything, then each kind, with how many of each wait on the viewer. Buttons, not links:
/// they filter the view, they do not leave it.
#[component]
pub fn Kinds() -> Element {
    let mut store: Store = use_context();
    let look = app::Look::read(store);
    let counts = store
        .snap
        .read()
        .as_ref()
        .map(|s| kind_counts(&s.items, look.viewer.as_deref()))
        .unwrap_or_default();
    let all: usize = counts.iter().map(|(_, n)| n).sum();
    let picked = look.kind;
    let mut choices: Vec<(Option<InboxKind>, &'static str, usize)> =
        vec![(None, "Everything", all)];
    choices.extend(counts.iter().map(|(k, n)| (Some(*k), k.label(), *n)));
    rsx! {
        div { class: "chips kinds", role: "group", aria_label: "Needs you by kind",
            for (k , label , n) in choices {
                button {
                    key: "{label}",
                    r#type: "button",
                    class: "chip",
                    "data-on": if picked == k { Some("") } else { None },
                    "aria-pressed": "{picked == k}",
                    onclick: move |_| {
                        store.kind.set(k);
                        app::settle(store);
                    },
                    "{label}"
                    if n > 0 {
                        span { class: "count", " {n}" }
                    }
                }
            }
        }
    }
}

/// A digit presses the numbered button of the row's strip, so a question is answered with one
/// key. Not while a field has the focus: there the digit is typed.
pub fn digit(store: Store, id: &str, e: KeyboardEvent) {
    let Key::Character(c) = e.key() else { return };
    let m = e.modifiers();
    if *store.typing.peek() || m.ctrl() || m.meta() || m.alt() || m.shift() {
        return;
    }
    if !matches!(
        c.as_str(),
        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
    ) {
        return;
    }
    crate::dom::press_inbox_act(id, &c);
}

/// A strip button that a digit key presses while its row has the focus.
#[component]
fn Keyed(n: usize, label: String, class: String, busy: bool, onclick: EventHandler<()>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "btn small {class}",
            "data-key": "{n}",
            "aria-keyshortcuts": "{n}",
            "aria-disabled": busy.then_some("true"),
            onclick: move |_| onclick.call(()),
            kbd { "{n}" }
            " {label}"
        }
    }
}

/// The strip under one Needs-you row: the facts, then what the item waits for and the way to
/// settle it. The answer field is its own component, so a live record never wipes it.
#[component]
pub fn Strip(item: ItemRow) -> Element {
    let mut store: Store = use_context();
    let Some(kind) = inbox_kind(&item) else {
        return rsx! {};
    };
    let now = *store.now.read();
    let signed = app::Look::read(store).viewer.is_some();
    let busy = pending(&store.writes.read(), &item.id);
    let facts = decision_facts(&item, now);
    let (answered, ho, words) = {
        let snap = store.snap.read();
        let s = snap.as_ref();
        (
            s.and_then(|s| s.answered.get(&item.id).cloned()),
            s.and_then(|s| s.handoffs.get(&item.id).cloned()),
            s.map(|s| question_text(&item, &s.questions))
                .unwrap_or_default(),
        )
    };
    let question = item.question.map(|q| q as u64);
    // A refused or failed answer leaves the row as it was and says why. Refused because someone
    // answered first, it shows the answer they recorded.
    let error = (kind == InboxKind::Question)
        .then(|| answer_error(&store.writes.read(), &item.id, question))
        .flatten()
        .map(|e| {
            if e.contains("not_open_question") {
                already_answered(answered.as_ref(), question).unwrap_or(e)
            } else {
                e
            }
        })
        .unwrap_or_default();
    let tries = if item.needs.as_deref() == Some("check_failed") {
        check_tries(&item)
    } else {
        Vec::new()
    };
    let id = item.id.clone();
    let can_answer =
        kind == InboxKind::Question && question.is_some() && can(WriteKind::Answer, &item, now);
    let proposal =
        matches!(kind, InboxKind::Triage | InboxKind::Review) && can(WriteKind::Accept, &item, now);
    let body = if !signed {
        rsx! {
            button { r#type: "button", class: "btn small", onclick: move |_| store.sign_in_open.set(true), "Sign in to act" }
        }
    } else if can_answer {
        rsx! { AnswerStrip { item: item.clone(), text: words.clone(), busy } }
    } else if proposal {
        rsx! { ProposalStrip { item: item.clone(), busy } }
    } else {
        let block = can(WriteKind::Block, &item, now);
        let unflag = can(WriteKind::Unflag, &item, now);
        let close = can(WriteKind::Close, &item, now);
        let released = item.needs.as_deref() == Some("flagged") && item.wait.is_some();
        let reason = released.then(|| {
            item.wait
                .as_ref()
                .and_then(|w| w.reason.clone())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "The release gave no reason.".into())
        });
        let n_unflag = 1 + usize::from(block);
        let n_close = n_unflag + usize::from(unflag);
        rsx! {
            if let Some(r) = reason {
                p { class: "inbox-question", "{r}" }
            }
            if can(WriteKind::FixCheck, &item, now) {
                FixForm {
                    field: "inbox-fix-{item.id}",
                    busy,
                    onsend: {
                        let id = id.clone();
                        move |note| app::write(store, vec![id.clone()], WriteArgs::FixCheck { note })
                    },
                }
            }
            div { class: "inbox-row",
                if block {
                    Keyed {
                        n: 1,
                        label: "Block until\u{2026}",
                        class: "primary",
                        busy,
                        onclick: {
                            let id = id.clone();
                            move |_| if !pending(&store.writes.peek(), &id) {
                                app::open_dialog(store, WriteDialog::Block(id.clone()))
                            }
                        },
                    }
                }
                if unflag {
                    Keyed {
                        n: if block { 2 } else { 1 },
                        label: if released { "Unflag\u{2026}" } else { "Unflag" },
                        class: if block { "" } else { "primary" },
                        busy,
                        onclick: {
                            let id = id.clone();
                            move |_| if !pending(&store.writes.peek(), &id) {
                                app::flag(store, std::slice::from_ref(&id), false)
                            }
                        },
                    }
                }
                if close {
                    Keyed {
                        n: if unflag { n_close } else { n_unflag },
                        label: "Close\u{2026}",
                        class: "danger-line",
                        busy,
                        onclick: {
                            let id = id.clone();
                            move |_| if !pending(&store.writes.peek(), &id) {
                                app::confirm(store, ConfirmKind::Close, std::slice::from_ref(&id))
                            }
                        },
                    }
                }
                span { class: "muted small", "Open the item for retries, notes and assigning." }
            }
        }
    };
    rsx! {
        div {
            class: "inbox-act",
            "data-kind": kind.key(),
            "aria-busy": busy.then_some("true"),
            p { class: if facts.overdue { "muted small inbox-facts overdue" } else { "muted small inbox-facts" },
                "{facts_line(&facts)}"
            }
            if !tries.is_empty() {
                div { class: "inbox-tries",
                    for (n , (title , url , log)) in tries.into_iter().enumerate() {
                        details { key: "{n}",
                            summary { "{title}" }
                            a { class: "small", href: "{url}", rel: "noreferrer", target: "_blank", "Open the job" }
                            pre { class: "tl-pre", "{log}" }
                        }
                    }
                }
            }
            if let Some(ho) = ho {
                super::panel::HandoffBlock { item: item.clone(), ho, place: Some(format!("inbox-{}", item.id)) }
            }
            {body}
            p { class: "field-error", id: "inbox-error-{item.id}", role: "alert", "{error}" }
        }
    }
}

/// An open question: its words, the agent's recommendation, a key per option and a field for
/// an answer in words. The recommendation is shown and never chosen for the person.
#[component]
fn AnswerStrip(item: ItemRow, text: String, busy: bool) -> Element {
    let store: Store = use_context();
    let mut words = use_signal(String::new);
    let mut problem = use_signal(|| None::<&'static str>);
    let options = item.options.clone().unwrap_or_default();
    let Some(question) = item.question.map(|q| q as u64) else {
        return rsx! {};
    };
    let id = item.id.clone();
    let opts = options.clone();
    let field = format!("inbox-text-{}", item.id);
    let field2 = field.clone();
    let submit = {
        let id = id.clone();
        move |e: FormEvent| {
            e.prevent_default();
            if pending(&store.writes.peek(), &id) {
                return;
            }
            let t = words.peek().clone();
            let p = check_answer(&opts, &t, None);
            problem.set(p);
            if p.is_some() {
                crate::dom::focus(&field2);
                return;
            }
            app::write(
                store,
                vec![id.clone()],
                WriteArgs::Answer {
                    question,
                    text: t,
                    chosen: None,
                },
            );
        }
    };
    let recommended = item.default.clone();
    rsx! {
        p { class: "inbox-question", "{text}" }
        if let Some(r) = &recommended {
            p { class: "muted small inbox-recommended", "The agent recommends: {r}" }
        }
        if !options.is_empty() {
            div { class: "inbox-options", role: "group", aria_label: "Options",
                for (n , o) in options.iter().take(9).enumerate() {
                    Keyed {
                        key: "{n}",
                        n: n + 1,
                        label: if recommended.as_deref() == Some(o.as_str()) { format!("{o} (recommended)") } else { o.clone() },
                        class: "",
                        busy,
                        onclick: {
                            let id = id.clone();
                            let o = o.clone();
                            move |_| if !pending(&store.writes.peek(), &id) {
                                app::write(
                                    store,
                                    vec![id.clone()],
                                    WriteArgs::Answer { question, text: String::new(), chosen: Some(o.clone()) },
                                )
                            }
                        },
                    }
                }
            }
        }
        form { class: "inbox-answer", onsubmit: submit,
            label { r#for: "{field}", class: "inline-label",
                if options.is_empty() { "Answer" } else { "Or answer in words" }
            }
            input {
                id: "{field}",
                r#type: "text",
                class: "inbox-input",
                autocomplete: "off",
                "aria-describedby": "inbox-error-{item.id} inbox-problem-{item.id}",
                "aria-invalid": problem.read().is_some().then_some("true"),
                value: "{words}",
                onfocus: move |_| super::palette::typing(store, true),
                onblur: move |_| super::palette::typing(store, false),
                oninput: move |e| words.set(e.value()),
            }
            button { r#type: "submit", class: "btn small", "aria-disabled": busy.then_some("true"), "Send" }
            span { class: "field-error", id: "inbox-problem-{item.id}", role: "alert", "{problem.read().unwrap_or_default()}" }
        }
    }
}

/// Triage's or a review's proposal: why, what it waits on and splits into, the tier, then
/// Accept with that tier in one action and Reject, which asks first.
#[component]
fn ProposalStrip(item: ItemRow, busy: bool) -> Element {
    let store: Store = use_context();
    let shown = shown_tier(&item);
    let mut tier = use_signal(|| shown.map(|t| t.to_string()).unwrap_or_default());
    use_effect(use_reactive!(|shown| if let Some(t) = shown {
        tier.set(t.to_string());
    }));
    let now = *store.now.read();
    let rejectable = can(WriteKind::Reject, &item, now);
    let p = item.proposal.clone();
    let id = item.id.clone();
    let field = format!("inbox-tier-{}", item.id);
    // Adjusting triage's advice: key 3 opens it. What was typed stays while the advice it was
    // written against does; triage answering again, or the edit landing, starts it over.
    let advise = p.as_ref().filter(|_| can_advise(&item)).and_then(|p| p.at);
    let base = p
        .as_ref()
        .map(|p| (p.at, p.depends_on.clone(), p.split.clone()));
    let opens = advise_opens(&id);
    let mut editing = use_signal(|| opens);
    let start = p.as_ref().map(advice_text).unwrap_or_default();
    let mut deps = use_signal(|| start.0.clone());
    let mut split = use_signal(|| start.1.clone());
    use_effect(use_reactive!(|base| {
        let (d, s) = base
            .as_ref()
            .map(|(_, d, s)| (d.join(", "), s.join("\n")))
            .unwrap_or_default();
        deps.set(d);
        split.set(s);
        editing.set(opens);
    }));
    rsx! {
        if let Some(p) = &p {
            if !p.why.is_empty() {
                p { class: "inbox-question", "{p.why}" }
            }
            if !p.depends_on.is_empty() {
                p { class: "muted small", "Waits on {p.depends_on.join(\", \")}" }
            }
            if !p.split.is_empty() {
                p { class: "muted small", "Split into {p.split.join(\", \")}" }
            }
        }
        div { class: "inbox-row",
            label { r#for: "{field}", class: "inline-label", "Tier" }
            TierSelect { id: field.clone(), current: shown, none: "No tier", value: tier }
            Keyed {
                n: 1,
                label: "Accept",
                class: "primary",
                busy,
                onclick: {
                    let id = id.clone();
                    move |_| if !pending(&store.writes.peek(), &id) {
                        let t = tier.peek().parse::<u32>().ok();
                        app::write(store, vec![id.clone()], WriteArgs::Accept { tier: t });
                    }
                },
            }
            if rejectable {
                Keyed {
                    n: 2,
                    label: "Reject\u{2026}",
                    class: "danger-line",
                    busy,
                    onclick: {
                        let id = id.clone();
                        move |_| if !pending(&store.writes.peek(), &id) {
                            app::confirm(store, ConfirmKind::Reject, std::slice::from_ref(&id))
                        }
                    },
                }
            }
            if advise.is_some() {
                Keyed {
                    n: 3,
                    label: "Adjust advice\u{2026}",
                    class: if *editing.read() { "ghost" } else { "" },
                    busy: false,
                    onclick: move |_| {
                        let was = *editing.peek();
                        editing.set(!was);
                    },
                }
            }
        }
        if let Some(at) = advise.filter(|_| *editing.read()) {
            AdviceForm { item: item.clone(), at, deps, split, editing }
        }
    }
}

/// The advice editor: what the proposal waits on and how to split it. Enter in the ids field or
/// Ctrl+Enter saves, Escape closes. The page checks what the tracker would refuse, and the
/// tracker and the fold still decide.
#[component]
fn AdviceForm(
    item: ItemRow,
    at: f64,
    deps: Signal<String>,
    split: Signal<String>,
    editing: Signal<bool>,
) -> Element {
    let store: Store = use_context();
    let mut problem = use_signal(String::new);
    let id = item.id.clone();
    let deps_field = format!("inbox-deps-{id}");
    let split_field = format!("inbox-split-{id}");
    let error = format!("inbox-advice-error-{id}");
    let focus = deps_field.clone();
    let save = {
        let id = id.clone();
        let item = item.clone();
        move || {
            if pending(&store.writes.peek(), &id) {
                return;
            }
            let d = parse_deps(&deps.peek());
            let s = parse_split(&split.peek());
            // A dependency may be in another project, so the check reads every project's items.
            let all = store.everything.peek().clone();
            let items = all.as_ref().map_or(&[][..], |a| &a.items[..]);
            let p = item.proposal.clone().unwrap_or_default();
            let why = check_advice(&item, &d, &s, items)
                .or_else(|| (!advice_changed(&p, &d, &s)).then(|| "Nothing changed.".to_string()));
            if let Some(why) = why {
                problem.set(why);
                return;
            }
            problem.set(String::new());
            app::write(
                store,
                vec![id.clone()],
                WriteArgs::Advice {
                    depends_on: d,
                    split: s,
                    proposal: at as u64,
                },
            );
        }
    };
    let on_key = {
        let mut save = save.clone();
        move |e: KeyboardEvent| {
            if e.key() == Key::Escape {
                e.prevent_default();
                e.stop_propagation();
                editing.set(false);
            } else if e.key() == Key::Enter && (e.modifiers().ctrl() || e.modifiers().meta()) {
                e.prevent_default();
                save();
            }
        }
    };
    let mut submit = save.clone();
    rsx! {
        form {
            class: "inbox-advice",
            id: "inbox-advice-{id}",
            aria_label: "Adjust triage\u{2019}s advice",
            onmounted: move |_| {
                crate::dom::focus(&focus);
            },
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                submit();
            },
            onkeydown: on_key,
            label { r#for: "{deps_field}", class: "field-label", "Waits on (item ids)" }
            input {
                id: "{deps_field}",
                r#type: "text",
                class: "inbox-input mono",
                autocomplete: "off",
                spellcheck: "false",
                "aria-describedby": "{error}",
                "aria-invalid": (!problem.read().is_empty()).then_some("true"),
                value: "{deps}",
                onfocus: move |_| super::palette::typing(store, true),
                onblur: move |_| super::palette::typing(store, false),
                oninput: move |e| deps.set(e.value()),
            }
            label { r#for: "{split_field}", class: "field-label", "Split into (one title per line)" }
            textarea {
                id: "{split_field}",
                class: "inbox-textarea",
                rows: "3",
                "aria-describedby": "{error}",
                value: "{split}",
                onfocus: move |_| super::palette::typing(store, true),
                onblur: move |_| super::palette::typing(store, false),
                oninput: move |e| split.set(e.value()),
            }
            div { class: "inbox-row",
                button { r#type: "submit", class: "btn small primary", "Save" }
                button { r#type: "button", class: "btn small", onclick: move |_| editing.set(false), "Cancel" }
                span { class: "hint", "Ctrl+Enter saves, Esc closes" }
            }
            p { class: "field-error", id: "{error}", role: "alert", "{problem}" }
        }
    }
}

/// Incidents over a day old that nobody has named a cause for, with the way to the Metrics
/// page where a person picks one. They wait on the team, not on one person.
#[component]
pub fn IncidentsWaiting() -> Element {
    use crate::logic::incidents::{heading, waiting_for_cause};
    let store: Store = use_context();
    let waiting = store
        .snap
        .read()
        .as_ref()
        .map(|s| waiting_for_cause(&s.incidents, crate::net::now_ms()))
        .unwrap_or_default();
    if waiting.is_empty() {
        return rsx! {};
    }
    let n = waiting.len();
    let lead = if n == 1 {
        "1 incident started over a day ago and has no cause named:".to_string()
    } else {
        format!("{n} incidents started over a day ago and have no cause named:")
    };
    rsx! {
        section { class: "surface inbox-incidents", aria_label: "Incidents waiting for a cause",
            p { class: "note", "{lead}" }
            ul { class: "child-list",
                for i in waiting {
                    li { key: "{i.source}-{i.id}", "{heading(&i)} in {i.env}" }
                }
            }
            button {
                r#type: "button",
                class: "btn small",
                onclick: move |_| app::open_view(store, crate::logic::views::View::Metrics),
                "Name the causes"
            }
        }
    }
}

/// Under a project, how many of the viewer's Needs you wait in other projects, with the way back
/// to every project. From `inbox-extras.ts`.
#[component]
pub fn Elsewhere() -> Element {
    let store: Store = use_context();
    let viewer = match &*store.auth.read() {
        app::Auth::SignedIn { person, .. } if store.tracker.read().is_some() => {
            Some(person.clone())
        }
        _ => None,
    };
    let project = store.project.read().clone();
    let all = store.everything.read().clone();
    let n = store
        .snap
        .read()
        .as_ref()
        .map(|s| {
            waiting_elsewhere(
                &s.items,
                all.as_ref().map(|a| a.items.as_slice()),
                viewer.as_deref(),
                project.as_deref(),
            )
        })
        .unwrap_or(0);
    if n == 0 {
        return rsx! {};
    }
    let verb = if n == 1 { "waits" } else { "wait" };
    rsx! {
        p { class: "note inbox-elsewhere",
            "{n} more {verb} on you in other projects. "
            button {
                r#type: "button",
                class: "btn small",
                onclick: move |_| app::show_project(store, None),
                "Show all projects"
            }
        }
    }
}

/// Below Needs you: the answers on their way to a worker, each until it finishes, asks again,
/// or its worker lets it go. Links only, so it takes no part in the list's selection or keys.
#[component]
pub fn AnsweredList() -> Element {
    let store: Store = use_context();
    let rows = store
        .snap
        .read()
        .as_ref()
        .map(|s| answered_rows(&s.items, &s.answered))
        .unwrap_or_default();
    if rows.is_empty() {
        return rsx! {};
    }
    let n = rows.len();
    rsx! {
        section { class: "surface wgroup answered", aria_labelledby: "answered-title",
            h2 { class: "wgroup-title", id: "answered-title",
                span { "Answered" }
                span { class: "count", "{n}" }
            }
            ul { class: "wrows",
                for (r , href , who) in rows.into_iter().map(|r| {
                    let href = format!("?{}", encode_item(&net::current_search(), View::Inbox, Some(&r.item)));
                    let who = if r.by.is_empty() { "Someone".to_string() } else { r.by.clone() };
                    (r, href, who)
                }) {
                    li { key: "{r.item}", class: "answered-item",
                        a {
                            class: "answered-link",
                            href: "{href}",
                            onclick: {
                                let id = r.item.clone();
                                move |e: MouseEvent| {
                                    let m = e.modifiers();
                                    if m.ctrl() || m.meta() || m.shift() {
                                        return;
                                    }
                                    e.prevent_default();
                                    app::open_item(store, Some(id.clone()));
                                }
                            },
                            span { class: "mono", "{r.item}" }
                            " {r.title}"
                        }
                        p { class: "small", "{who} answered: {r.answer}" }
                        p { class: if r.holder.is_some() { "muted small picked" } else { "muted small" }, "{answered_status(&r)}" }
                    }
                }
            }
        }
    }
}

/// Whether the advice editor starts open: only the built-in log does that, with `advise=ID`,
/// so a screenshot can show it without a click.
fn advise_opens(id: &str) -> bool {
    #[cfg(feature = "fixture")]
    {
        crate::app::fixture_param("advise").as_deref() == Some(id)
    }
    #[cfg(not(feature = "fixture"))]
    {
        let _ = id;
        false
    }
}
