//! The side panel for the open item: what the fold recorded on it, nothing inferred. Its
//! sentences come from `logic::activity`, `logic::story` and `logic::handoff`; this module
//! only lays them out. Opening an item keeps it in the address, so a link opens it too.

use dioxus::prelude::*;

use crate::app::{self, Conn, Store, WriteDialog};
use crate::logic::activity::{
    ActivityEvent, abs_time, history, linked, money, now_line, since, timeline,
};
use crate::logic::card::{needs_line, stage_line, upstream_ref, upstream_url};
use crate::logic::handoff::{
    DIFF_NOTE, Handoff, assumed_text, assumption_line, checks_text, diff_text, failed_text,
    mark_text, marks, pr_url,
};
use crate::logic::overlap::CardOverlaps;
use crate::logic::replay::{moment, steps};
use crate::logic::stages::stage_label;
use crate::logic::story::{
    Story, attempt_flags, cited_steps, cited_text, decision_count, flags_for, fork_text,
    known_offsets, phase_label, rating_choices, rating_text,
};
use crate::logic::views::{Facet, encode_item, value_of};
use crate::logic::writes::{WriteArgs, can_rate, pending, redo_block};
use crate::model::{BlockedRow, ItemRow};
use crate::net;

use super::work::capitalize;

/// The timeline shows this many entries until a person asks for all.
const SHOWN: usize = 30;

/// The panel, when an item is open. Keyed by the item, so what a person opened or asked to
/// see in one item's panel does not carry over to the next.
#[component]
pub fn Panel() -> Element {
    let store: Store = use_context();
    let open = store.open.read().clone();
    match open {
        Some(id) => rsx! {
            PanelFor { key: "{id}", id: id.clone() }
        },
        None => rsx! {},
    }
}

/// Closes the panel and gives the focus back to the row it was opened from.
pub fn close(mut store: Store) {
    app::open_item(store, None);
    store.focus_rows.set(true);
}

/// Opens `id` from a link in the panel. A link keeps its address, so a modified click on the
/// web opens it in a new tab instead.
fn follow(store: Store, e: &MouseEvent, id: &str) {
    #[cfg(feature = "web")]
    {
        let m = e.modifiers();
        if m.meta() || m.ctrl() || m.shift() {
            return;
        }
    }
    e.prevent_default();
    app::open_item(store, Some(id.to_string()));
}

fn href(store: Store, id: &str) -> String {
    format!(
        "?{}",
        encode_item(&net::current_search(), *store.view.peek(), Some(id))
    )
}

/// Moves to the element `id` in the panel, opening any fold that holds it.
fn jump(id: &str) {
    crate::dom::reveal(id);
}

/// The element id a story record gets, so a reference can move to it.
fn at_id(offset: f64) -> String {
    format!("story-at-{offset}")
}

#[component]
fn PanelFor(id: String) -> Element {
    let store: Store = use_context();
    // Opening an item moves the focus into the panel, without landing on Close.
    use_effect(move || {
        crate::dom::focus_still("panel");
    });
    let snap = store.snap.read();
    let now = *store.now.read();
    let item = snap
        .as_ref()
        .and_then(|s| s.items.iter().find(|i| i.id == id))
        .cloned();
    let activity = store.activity.read();
    let events: Vec<ActivityEvent> = activity.get(&id).cloned().unwrap_or_default();
    let why = match (&item, &*store.conn.read()) {
        (Some(_), _) => None,
        (None, Conn::Live | Conn::Fixture) => Some(format!("The log has no item {id}.")),
        (None, Conn::Stopped { .. }) => {
            Some("The page stopped before it finished reading the log.".to_string())
        }
        (None, Conn::Retrying { .. }) => Some(
            "The gateway cannot be reached, so the log has not been read. Trying again."
                .to_string(),
        ),
        (None, _) => Some("Still reading the log.".to_string()),
    };
    let blocked: Vec<BlockedRow> = snap.as_ref().map(|s| s.blocked.clone()).unwrap_or_default();
    rsx! {
        div { class: "panel-scrim", onclick: move |_| close(store) }
        aside {
            class: "panel",
            id: "panel",
            tabindex: "-1",
            aria_labelledby: "panel-title",
            header { class: "panel-head",
                Ids { item: item.clone(), id: id.clone() }
                button {
                    r#type: "button",
                    class: "btn ghost small",
                    aria_label: "Close the item",
                    title: "Close (Esc)",
                    onclick: move |_| close(store),
                    "Close"
                }
            }
            match (item, why) {
                (Some(item), _) => {
                    let now_line = now_line(&item, &blocked, &events, now);
                    let s = snap.as_ref().expect("an item comes from a snapshot");
                    let overlaps = s.overlaps.get(&item.id).cloned();
                    let handoff = s.handoffs.get(&item.id).cloned();
                    let story = s.stories.get(&item.id).cloned();
                    rsx! {
                        h2 { class: "panel-title", id: "panel-title", "{item.title}" }
                        section { class: "now", "data-tone": now_line.tone.key(), aria_labelledby: "now-title",
                            h3 { class: "panel-sec", id: "now-title", "Now" }
                            p { class: "now-text", "{now_line.text}" }
                        }
                        super::actions::Actions { item: item.clone() }
                        Fields { item: item.clone() }
                        if let Some(card) = overlaps.filter(|c| !c.notes.is_empty()) {
                            Overlaps { card }
                        }
                        if let Some(ho) = handoff {
                            HandoffBlock { item: item.clone(), ho, place: None }
                        }
                        if let Some(story) = story.clone() {
                            Replay { item: item.id.clone(), events: events.clone(), story: story.clone(), now }
                            StorySection { item: item.clone(), story }
                        }
                        if let Some(r) = item.retro.clone() {
                            RetroOf { item: item.clone(), r }
                        }
                        Linked { item: item.clone() }
                        if !item.incidents.is_empty() {
                            IncidentsOf { item: item.clone() }
                        }
                        if let Some(s) = item.structure.clone() {
                            StructureOf { item: item.clone(), s }
                        }
                        if let Some(repo) = item.repo.clone() {
                            AgentSliceBlock { item: item.clone(), repo }
                        }
                        Timeline { events: events.clone(), now }
                        History { item: item.clone(), events, story, now }
                    }
                }
                (None, why) => {
                    let why = why.unwrap_or_default();
                    rsx! {
                        h2 { class: "panel-title", id: "panel-title", "No such item" }
                        p { class: "muted", "{why}" }
                    }
                }
            }
        }
    }
}

/// What an agent holding the item is given of its repo's architecture map, as the fold builds
/// the same slice the tracker hands out: the parts the work sits in with what they use and what
/// uses them, what holds them and what they declare. A box opens the full map there. Nothing
/// shows for a repo with no map.
#[component]
fn AgentSliceBlock(item: ItemRow, repo: String) -> Element {
    let store: Store = use_context();
    let read_repo = repo.clone();
    let tree = use_resource(move || {
        let r = read_repo.clone();
        async move {
            app::arch_read(store, Some(r))
                .await
                .map(|v| crate::logic::arch::parse_tree(&v).tree)
        }
    });
    let Some(Ok(Some(tree))) = tree.read().clone() else {
        return rsx! {};
    };
    let Some(Ok(Some(slice))) = app::arch_slice(store, &repo, &tree, &item.id) else {
        return rsx! {};
    };
    let held = item.held_attempt.is_some();
    let open = move |at: Option<String>, part: Option<String>| {
        let repo = repo.clone();
        let item = item.id.clone();
        move |_| {
            app::show_arch(
                store,
                crate::logic::arch::ArchView {
                    repo: Some(repo.clone()),
                    at: at.clone(),
                    part: part.clone(),
                    item: Some(item.clone()),
                    ..Default::default()
                },
            )
        }
    };
    let spots: Vec<_> = slice.in_role("spot").cloned().collect();
    let parents: Vec<_> = slice.in_role("parent").cloned().collect();
    let children: Vec<_> = slice.in_role("child").cloned().collect();
    let cut = slice.cut_text();
    rsx! {
        section { class: "panel-block", aria_labelledby: "slice-title",
            h3 { class: "panel-sec", id: "slice-title", "What the agent was given" }
            if let Some(why) = slice.unplaced_text() {
                p { class: "muted", "{why}" }
            }
            if !parents.is_empty() {
                p { class: "muted",
                    "In "
                    {parents.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")}
                }
            }
            div { class: "slice-map",
                for e in spots.iter() {
                    {
                        let parent = e.id.rsplit_once('/').map(|(p, _)| p.to_owned());
                        let uses: Vec<String> = e.uses.iter().map(|l| slice.name_of(&l.other).to_owned()).collect();
                        let users: Vec<String> = e.used_by.iter().map(|l| slice.name_of(&l.other).to_owned()).collect();
                        rsx! {
                            div { key: "{e.id}", class: "slice-row",
                                div { class: "slice-side",
                                    if !users.is_empty() {
                                        span { class: "muted", "Used by " }
                                        "{users.join(\", \")}"
                                    }
                                }
                                button {
                                    class: crate::logic::arch::spot_class(held),
                                    r#type: "button",
                                    title: "Open the map at {e.name}",
                                    onclick: open(parent.clone(), Some(e.id.clone())),
                                    strong { "{e.name}" }
                                    span { class: "muted", " {crate::logic::arch::kind_label(&e.kind)}" }
                                    if let Some(about) = &e.about {
                                        span { class: "slice-about", "{about}" }
                                    }
                                }
                                div { class: "slice-side",
                                    if !uses.is_empty() {
                                        span { class: "muted", "Uses " }
                                        "{uses.join(\", \")}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !children.is_empty() {
                p { class: "muted",
                    "Declares "
                    {children.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", ")}
                }
            }
            p {
                if let Some(cut) = cut {
                    span { class: "muted", "{cut}. " }
                }
                button {
                    class: "btn small link-like",
                    r#type: "button",
                    onclick: open(None, None),
                    "Open the full map"
                }
            }
        }
    }
}

/// The upstream reference leads; the KBL id stays beside it, and a press copies it.
#[component]
fn Ids(item: Option<ItemRow>, id: String) -> Element {
    let mut copied = use_signal(|| false);
    let r = item.as_ref().and_then(upstream_ref);
    let text = id.clone();
    rsx! {
        span { class: "panel-ids",
            if let Some(r) = r {
                strong { class: "panel-ref", "{r}" }
            }
            button {
                r#type: "button",
                class: "id-copy",
                title: "Copy the item id",
                aria_label: "Copy item id {id}",
                "data-copied": if copied() { Some("") } else { None },
                onclick: move |_| {
                    crate::dom::copy_text(&text);
                    copied.set(true);
                    spawn(async move {
                        net::sleep(1500).await;
                        copied.set(false);
                    });
                },
                "{id}"
                if copied() {
                    span { class: "sr-only", " copied" }
                }
            }
        }
    }
}

/// The recorded fields: a field with no value is left out, not shown as "none".
#[component]
fn Fields(item: ItemRow) -> Element {
    let upstream = upstream_ref(&item).map(|r| (r, upstream_url(&item)));
    let needs = item.needs.as_ref().map(|_| needs_line(&item));
    let who = item.assignee_person().map(str::to_string);
    // The stage has its own line above, so its facet is not repeated.
    let facets: Vec<(&str, String)> = Facet::ALL
        .into_iter()
        .filter(|f| *f != Facet::Stage)
        .filter_map(|f| value_of(&item, f).map(|v| (f.label(), v)))
        .collect();
    rsx! {
        dl { class: "fields",
            if let Some((r, url)) = upstream {
                dt { "Upstream" }
                dd {
                    if let Some(url) = url {
                        a { href: "{url}", target: "_blank", rel: "noopener noreferrer", "{r}" }
                    } else {
                        "{r}"
                    }
                }
            }
            dt { "Stage" }
            dd { "{stage_line(&item)}" }
            if let Some(n) = needs {
                dt { "Needs you" }
                dd { "{n}" }
            }
            if let Some(w) = who {
                dt { "Assigned to" }
                dd { "{w}" }
            }
            for (label, v) in facets {
                dt { "{label}" }
                dd { "{v}" }
            }
        }
    }
}

/// An item's id as a link that opens it in the panel.
#[component]
pub(super) fn ItemLink(id: String, label: Option<String>) -> Element {
    let store: Store = use_context();
    let to = href(store, &id);
    let text = label.unwrap_or_else(|| id.clone());
    rsx! {
        a {
            class: "item-link",
            href: "{to}",
            onclick: move |e| follow(store, &e, &id),
            "{text}"
        }
    }
}

/// The items this one shares files with, and the dependency the tracker suggests.
#[component]
fn Overlaps(card: CardOverlaps) -> Element {
    rsx! {
        section { class: "panel-block", aria_labelledby: "overlap-title",
            h3 { class: "panel-sec", id: "overlap-title", "Same files" }
            ul { class: "overlap-notes",
                for note in card.notes.iter() {
                    li { key: "{note.other}",
                        p { "Shares files with " ItemLink { id: note.other.clone() } "." }
                        ul { class: "file-list",
                            for f in note.files.iter() {
                                li { key: "{f}", code { "{f}" } }
                            }
                            if note.more_files > 0 {
                                li { class: "muted", "+{note.more_files} more" }
                            }
                        }
                        p { class: "muted", "Suggested: {note.suggest}." }
                    }
                }
            }
            if card.more > 0 {
                p { class: "muted",
                    "+{card.more} more "
                    if card.more == 1 { "overlap" } else { "overlaps" }
                }
            }
        }
    }
}

/// What the latest finished attempt handed off: its summary, its logged edits, the pull
/// request's checks, its failed steps and the reviewer's mark. Every line is a recorded field.
#[component]
pub(super) fn HandoffBlock(item: ItemRow, ho: Handoff, place: Option<String>) -> Element {
    let store: Store = use_context();
    let rater = can_mark(store, &item);
    let attempt = ho.attempt;
    let url = pr_url(item.pr.as_deref());
    let checks = checks_text(&item);
    let failed = failed_text(&ho);
    let assumed = assumed_text(&ho);
    let diff = diff_text(&ho);
    // Ids are the panel's own, or carry the place, so one under each Needs-you row is unique.
    let prefix = place
        .as_deref()
        .map_or_else(String::new, |p| format!("{p}-"));
    let title_id = format!("{prefix}handoff-title");
    let mark_id = format!("{prefix}handoff-mark");
    rsx! {
        section {
            class: if place.is_some() { "handoff inbox-handoff" } else { "panel-block handoff" },
            aria_labelledby: "{title_id}",
            h3 { class: "panel-sec", id: "{title_id}", "Attempt {ho.attempt} handed off" }
            if let Some(s) = &ho.summary {
                p { span { class: "label", "Summary " } "{s}" }
            } else {
                p { class: "muted", "No summary note recorded." }
            }
            ul { class: "facts",
                li { title: DIFF_NOTE, aria_label: "{diff}. {DIFF_NOTE}",
                    span { class: "label", "Diff " }
                    "{diff}"
                }
                if let Some(pr) = &item.pr {
                    li {
                        span { class: "label", "Pull request " }
                        if let Some(url) = url {
                            a { href: "{url}", target: "_blank", rel: "noopener noreferrer", "{pr}" }
                        } else {
                            "{pr}"
                        }
                    }
                }
                if let Some(c) = checks {
                    li { "data-checks": item.pr_checks.clone(),
                        span { class: "label", "Checks " }
                        "{c.trim_start_matches(\"Checks \")}"
                    }
                }
                if item.pr_phase.as_deref() == Some("open") {
                    for gap in item.verification_gaps.iter() {
                        li { key: "{gap}", span { class: "label", "Not merge-ready " } "{gap}" }
                    }
                }
                if let Some(f) = failed {
                    li { span { class: "label", "Steps " } "{f}" }
                }
                if let Some(a) = assumed {
                    li { span { class: "label", "Assumed " } "{a}" }
                }
            }
            if !ho.assumptions.is_empty() {
                ul { class: "assumptions",
                    for a in ho.assumptions.iter() {
                        li { key: "{a.offset}", title: "{a.why}",
                            "{assumption_line(a)}"
                            if !a.why.is_empty() {
                                span { class: "muted", " because {a.why}" }
                            }
                        }
                    }
                }
            }
            if !ho.failed_steps.is_empty() {
                ul { class: "steps",
                    for f in ho.failed_steps.iter() {
                        li { key: "{f.offset}",
                            code { "{f.command}" }
                            span { class: "muted", " exit {f.exit_code}, step {f.offset}" }
                        }
                    }
                }
            }
            p { class: "handoff-mark",
                span { class: "muted", id: "{mark_id}", "{mark_text(ho.accurate)}. " }
                if rater {
                    for (accurate, label, pressed) in marks(ho.accurate) {
                        button {
                            key: "{accurate}",
                            r#type: "button",
                            class: "btn small",
                            "aria-pressed": if pressed { "true" } else { "false" },
                            "aria-describedby": "{mark_id}",
                            onclick: {
                                let id = item.id.clone();
                                move |_| rate(store, &id, attempt, accurate)
                            },
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}

/// Whether the viewer can mark summaries: signed in, on a log that takes the mark.
fn can_mark(store: Store, item: &ItemRow) -> bool {
    app::signed_in(store).is_some() && can_rate(item)
}

/// Marks the summary of `attempt`. The other mark replaces it, so it asks nothing first.
fn rate(store: Store, id: &str, attempt: u32, accurate: bool) {
    if !pending(&store.writes.peek(), id) {
        app::write(
            store,
            vec![id.to_string()],
            WriteArgs::Rate { attempt, accurate },
        );
    }
}

/// A reference to a record of the story: a button that moves there when the section draws
/// that record, plain text when it does not.
#[component]
fn Ref(label: String, offset: f64, known: Vec<f64>) -> Element {
    if known.contains(&offset) {
        rsx! {
            button {
                r#type: "button",
                class: "ref",
                onclick: move |_| jump(&at_id(offset)),
                "{label}"
            }
        }
    } else {
        rsx! { "{label}" }
    }
}

#[component]
fn FlagList(flags: Vec<crate::logic::story::Flag>, known: Vec<f64>) -> Element {
    if flags.is_empty() {
        return rsx! {};
    }
    rsx! {
        ul { class: "flags",
            for f in flags {
                li { "data-rule": "{f.rule}",
                    span { class: "flag-text", "{f.message}" }
                    if let Some(d) = f.decision {
                        " "
                        Ref { label: format!("decision {d}"), offset: d, known: known.clone() }
                    } else {
                        ". Attempt {f.attempt}"
                    }
                    for o in f.offsets.iter() {
                        " "
                        Ref { label: format!("offset {o}"), offset: *o, known: known.clone() }
                    }
                }
            }
        }
    }
}

/// The scrubber over the item's recorded steps. It explains the step where it is let go,
/// and nothing while it is being dragged.
#[component]
fn Replay(item: String, events: Vec<ActivityEvent>, story: Story, now: f64) -> Element {
    // Where the scrubber was let go and where it is being dragged, as offsets, so records
    // that arrive meanwhile move neither. Each names its item: the panel is reused.
    let mut released = use_signal(|| None::<(String, f64)>);
    let mut dragged = use_signal(|| None::<(String, f64)>);
    let at = steps(&events, &story);
    if at.is_empty() {
        return rsx! {};
    }
    let held = |s: Option<(String, f64)>| s.filter(|(id, _)| *id == item).map(|(_, o)| o);
    let (released_at, dragged_at) = (held(released()), held(dragged()));
    let last = at.len() - 1;
    let index = dragged_at
        .or(released_at)
        .map_or(last, |o| at.partition_point(|a| *a < o).min(last));
    let place = format!("Step {} of {}, record {}", index + 1, at.len(), at[index]);
    let shown = released_at.filter(|_| dragged_at.is_none());
    let seen = shown.map(|o| moment(&events, &story, o));
    let (stops, dragging) = (at.clone(), item.clone());
    // `change` does not fire when a drag ends where it began, so the pointer's release
    // lets go too.
    let mut let_go = move || {
        if let Some(d) = dragged.take() {
            released.set(Some(d));
        }
    };
    rsx! {
        section { class: "panel-block replay", aria_labelledby: "replay-title",
            h3 { class: "panel-sec", id: "replay-title", "Replay" }
            input {
                r#type: "range",
                min: "0",
                max: "{last}",
                step: "1",
                value: "{index}",
                aria_label: "Recorded step",
                aria_valuetext: "{place}",
                oninput: move |e| {
                    if let Some(o) = e.value().parse::<usize>().ok().and_then(|i| stops.get(i)) {
                        dragged.set(Some((dragging.clone(), *o)));
                    }
                },
                // The page's own shortcuts cancel these keys, and the scrubber would not move.
                onkeydown: move |e: KeyboardEvent| {
                    if matches!(
                        e.key(),
                        Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::Home
                            | Key::End
                    ) {
                        e.stop_propagation();
                    }
                },
                onchange: move |_| let_go(),
                onpointerup: move |_| let_go(),
                onpointercancel: move |_| let_go(),
            }
            p { class: "muted small", "{place}" }
            div { aria_live: "polite",
                if let Some(m) = seen {
                    h4 { "So far" }
                    match &m.decision {
                        Some((_, d)) => rsx! { p { "{d.so_far}" } },
                        None => rsx! { p { class: "muted", "No decision had been recorded yet." } },
                    }
                    h4 { "Right now" }
                    if let Some(e) = &m.event {
                        p {
                            strong { "{e.title}" }
                            span { class: "muted", " {e.who} · " }
                            Ago { ms: e.at_ms, now }
                        }
                        if let Some(d) = &e.detail {
                            p { "{d}" }
                        }
                        if let Some(out) = e.output.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                            details { class: "tl-output",
                                summary { "Output tail" }
                                pre { "{out}" }
                            }
                        }
                    } else if let Some((_, d)) = &m.decision {
                        p {
                            strong { "{d.chosen}" }
                            span { class: "muted", " {d.by}, attempt {d.attempt}" }
                        }
                    }
                    if let Some((phase, d)) = &m.decision {
                        h4 { "Why" }
                        p { "{d.why}" }
                        p { class: "muted small",
                            "{phase_label(phase)} decision {d.offset}, attempt {d.attempt}: {d.chosen}"
                        }
                        if !m.evidence.is_empty() {
                            ul { class: "evidence",
                                for c in m.evidence.iter() {
                                    li { key: "{c.offset}", "{cited_text(c)}" }
                                }
                            }
                        }
                    }
                } else {
                    p { class: "muted",
                        "Let go of the scrubber, or use the arrow keys, to see what had been recorded by that step."
                    }
                }
            }
        }
    }
}

/// The decisions the working agent recorded, by phase, with the edits and evidence behind each
/// and the flags where a claim and the recorded steps disagree.
#[component]
fn StorySection(item: ItemRow, story: Story) -> Element {
    let store: Store = use_context();
    let rater = can_mark(store, &item);
    let writer = app::signed_in(store).is_some();
    // Why no decision offers a redo, once, when the same reason holds for every attempt.
    let reasons: std::collections::BTreeSet<Option<&str>> = story
        .attempts
        .iter()
        .map(|a| redo_block(&item, Some(&story), a.attempt))
        .collect();
    let redo_note = match reasons.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(only)] if writer => Some(format!("Redo is not available: {only}")),
        _ => None,
    };
    let redoable: Vec<u32> = story
        .attempts
        .iter()
        .filter(|a| writer && redo_block(&item, Some(&story), a.attempt).is_none())
        .map(|a| a.attempt)
        .collect();
    let known = known_offsets(&story);
    let n = decision_count(&story);
    let attempts = story.attempts.len();
    let steps = cited_steps(&story);
    let loose: Vec<_> = attempt_flags(&story).into_iter().cloned().collect();
    let forks: Vec<_> = story
        .attempts
        .iter()
        .filter_map(|a| fork_text(a).zip(a.forked_from.map(|f| f.1)))
        .collect();
    let rated: Vec<_> = story
        .attempts
        .iter()
        .filter(|a| a.done)
        .map(|a| {
            (
                a.attempt,
                rating_text(a).map_or("Not marked yet. ".to_string(), |t| format!("{t}. ")),
                rating_choices(a),
            )
        })
        .collect();
    rsx! {
        section { class: "panel-block story", aria_labelledby: "story-title",
            h3 { class: "panel-sec", id: "story-title", "Story" }
            p { class: "muted",
                "{n} recorded "
                if n == 1 { "decision" } else { "decisions" }
                " across {attempts} "
                if attempts == 1 { "attempt" } else { "attempts" }
                ". Flags come from fixed rules over what was recorded; a step nobody recorded is invisible to them."
            }
            if let Some(n) = redo_note {
                p { class: "muted small", "{n}" }
            }
            FlagList { flags: loose, known: known.clone() }
            if !forks.is_empty() {
                ul { class: "forks", aria_label: "Redos",
                    for (text, at) in forks {
                        li { "{text} "
                            Ref { label: format!("Go to decision {at}"), offset: at, known: known.clone() }
                        }
                    }
                }
            }
            for g in story.groups.iter() {
                div { class: "phase", "data-phase": "{g.phase}",
                    h4 { "{phase_label(&g.phase)}" }
                    ol { class: "decisions",
                        for d in g.decisions.iter() {
                            li {
                                key: "{d.offset}",
                                class: "decision",
                                id: at_id(d.offset),
                                tabindex: "-1",
                                "data-at": "{d.offset}",
                                "data-attempt": "{d.attempt}",
                                p { class: "chosen",
                                    strong { "{d.chosen}" }
                                    span { class: "muted", " decision {d.offset}, attempt {d.attempt}, {d.by}" }
                                    if d.assumed {
                                        span { class: "muted", ", assumed without asking" }
                                    }
                                }
                                if !d.question.is_empty() {
                                    p { class: "muted", "{d.question}" }
                                }
                                if !d.why.is_empty() {
                                    p { span { class: "label", "Why " } "{d.why}" }
                                }
                                if !d.so_far.is_empty() {
                                    p { span { class: "label", "So far " } "{d.so_far}" }
                                }
                                if !d.options.is_empty() {
                                    p { class: "muted", "Considered: {d.options.join(\", \")}" }
                                }
                                if let Some(rc) = &d.revert_check {
                                    p {
                                        span { class: "label", "Revert check " }
                                        "{rc.test}: "
                                        if d.proven { "failed without the fix, passed with it" } else { "did not prove it" }
                                        ". "
                                        strong { "{rc.badge()}" }
                                        if let Some(url) = rc.url.clone().filter(|u| u.starts_with("https://")) {
                                            " "
                                            a { href: "{url}", target: "_blank", rel: "noreferrer", "check run" }
                                        }
                                    }
                                }
                                if !d.evidence.is_empty() {
                                    ul { class: "evidence",
                                        for c in d.evidence.iter() {
                                            li {
                                                if c.found.is_some() {
                                                    Ref { label: cited_text(c), offset: c.offset, known: known.clone() }
                                                } else {
                                                    "{cited_text(c)}"
                                                }
                                            }
                                        }
                                    }
                                }
                                if !d.edits.is_empty() {
                                    ul { class: "edits",
                                        for e in d.edits.iter() {
                                            li { key: "{e.offset}", id: at_id(e.offset), tabindex: "-1",
                                                details {
                                                    summary { code { "{e.file}" } " (edit {e.offset})" }
                                                    if let Some(h) = e.hunk.text() {
                                                        pre { class: "hunk", "{h}" }
                                                    } else {
                                                        p { class: "muted", "The hunk is stored as an artifact." }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                FlagList {
                                    flags: flags_for(&story, d.offset).into_iter().cloned().collect::<Vec<_>>(),
                                    known: known.clone(),
                                }
                                if redoable.contains(&d.attempt) {
                                    p {
                                        button {
                                            r#type: "button",
                                            class: "btn small",
                                            aria_label: "Redo from decision {d.offset} on attempt {d.attempt}",
                                            title: "Start a new attempt that branches from this decision",
                                            onclick: {
                                                let (id, at) = (item.id.clone(), d.offset);
                                                move |_| app::open_dialog(store, WriteDialog::Redo { item: id.clone(), pick: Some(at) })
                                            },
                                            "Redo from here"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !rated.is_empty() {
                div { class: "phase",
                    h4 { "Is the summary accurate?" }
                    ul { class: "plain-list",
                        for (a, said, choices) in rated {
                            li { key: "{a}", class: "rating",
                                span { class: "label", id: "rating-{a}", "Attempt {a} summary " }
                                span { class: "muted", "{said}" }
                                if rater {
                                    for (accurate, label, pressed) in choices {
                                        button {
                                            key: "{accurate}",
                                            r#type: "button",
                                            class: "btn small",
                                            "aria-pressed": if pressed { "true" } else { "false" },
                                            "aria-describedby": "rating-{a}",
                                            onclick: {
                                                let id = item.id.clone();
                                                move |_| rate(store, &id, a, accurate)
                                            },
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !steps.is_empty() {
                div { class: "phase",
                    h4 { "Cited steps" }
                    ul { class: "plain-list",
                        for c in steps {
                            li { key: "{c.offset}", id: at_id(c.offset), tabindex: "-1",
                                code { "{c.command}" }
                                span { class: "muted", " exit {c.exit_code}, step {c.offset}" }
                            }
                        }
                    }
                }
            }
            if !story.people.is_empty() {
                div { class: "phase",
                    h4 { "People" }
                    ul { class: "plain-list",
                        for p in story.people.iter() {
                            li { key: "{p.offset}", id: at_id(p.offset), tabindex: "-1",
                                span { class: "muted",
                                    "{p.by} ({p.input.replace('_', \" \")}"
                                    if let Some(a) = p.attempt { ", attempt {a}" }
                                    ", record {p.offset}) "
                                }
                                "{p.text.text().unwrap_or(\"Stored as an artifact.\")}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The pull request with its checks, child work with the answer each recorded, and what this
/// item waits on, relates to or holds back. Each id opens that item.
#[component]
fn Linked(item: ItemRow) -> Element {
    let store: Store = use_context();
    let snap = store.snap.read();
    let Some(s) = snap.as_ref() else {
        return rsx! {};
    };
    let acts = store.activity.read();
    let l = linked(&item, &s.items, &s.blocked, &acts);
    let pr = crate::logic::card::pr_text(&item).map(|t| match &item.failing_check {
        Some(c) => format!("{t}: {c}"),
        None => t,
    });
    let pr_link = pr_url(item.pr.as_deref()).filter(|_| item.source.as_deref() == Some("github"));
    let waits: Vec<_> = s
        .blocked
        .iter()
        .find(|b| b.id == item.id)
        .map(|row| {
            let note = crate::logic::card::waits_on(row);
            row.waits_on
                .iter()
                .zip(note.split(", ").map(str::to_string))
                .map(|(b, text)| {
                    let rest = text
                        .strip_prefix(b.id.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    (b.id.clone(), b.title.clone(), rest)
                })
                .collect()
        })
        .unwrap_or_default();
    let related: Vec<(String, String)> = item
        .related
        .iter()
        .map(|id| {
            let title = s
                .items
                .iter()
                .find(|x| &x.id == id)
                .map(|x| x.title.clone())
                .unwrap_or_default();
            (id.clone(), title)
        })
        .collect();
    if pr.is_none()
        && l.children.is_empty()
        && waits.is_empty()
        && l.blocks.is_empty()
        && related.is_empty()
        && item.runs.is_empty()
    {
        return rsx! {};
    }
    rsx! {
        section { class: "panel-block linked", aria_labelledby: "linked-title",
            h3 { class: "panel-sec", id: "linked-title", "Linked work" }
            if let Some(pr) = pr {
                h4 { "Pull request" }
                ul { class: "plain-list",
                    li {
                        if let Some(url) = pr_link {
                            a { href: "{url}", target: "_blank", rel: "noopener noreferrer", "{pr}" }
                        } else {
                            "{pr}"
                        }
                    }
                }
            }
            if !item.runs.is_empty() {
                h4 { "Workflow runs" }
                ul { class: "plain-list",
                    for r in item.runs.iter() {
                        li { key: "{r.url}",
                            // The fold takes only an https Actions run link.
                            a { href: "{r.url}", target: "_blank", rel: "noopener noreferrer",
                                "Run {r.url.rsplit('/').next().unwrap_or_default()}"
                            }
                            " "
                            span { class: "chip", "{r.status()}" }
                            if !r.wants.is_empty() {
                                span { class: "muted", " {r.wants}" }
                            }
                        }
                    }
                }
            }
            if !l.children.is_empty() {
                h4 { "Child work" }
                ul { class: "plain-list",
                    for c in l.children.iter() {
                        li { key: "{c.id}",
                            ItemLink { id: c.id.clone(), label: capitalize(&c.work) }
                            " "
                            span { class: "chip", "{stage_label(&c.stage)}" }
                            " {c.title}"
                            if let Some(a) = &c.answer {
                                p { class: "answer", span { class: "label", "Answer " } "{a}" }
                            }
                        }
                    }
                }
            }
            if !waits.is_empty() {
                h4 { "Waits on" }
                ul { class: "plain-list",
                    for (id, title, note) in waits {
                        li { key: "{id}",
                            ItemLink { id: id.clone() }
                            if let Some(t) = title { " {t}" }
                            if !note.is_empty() { span { class: "muted", " {note}" } }
                        }
                    }
                }
            }
            if !related.is_empty() {
                h4 { "Related" }
                ul { class: "plain-list",
                    for (id, title) in related {
                        li { key: "{id}", ItemLink { id: id.clone() } " {title}" }
                    }
                }
            }
            if !l.blocks.is_empty() {
                h4 { "Blocks" }
                ul { class: "plain-list",
                    for (id, title) in l.blocks.iter() {
                        li { key: "{id}", ItemLink { id: id.clone() } " {title}" }
                    }
                }
            }
        }
    }
}

/// A relative time that keeps its absolute value in the title, read out with the relative one.
#[component]
fn Ago(ms: f64, now: f64) -> Element {
    let abs = abs_time(ms);
    rsx! {
        time { class: "ago", title: "{abs}", tabindex: "0",
            "{since(ms, now)}"
            span { class: "sr-only", ", {abs}" }
        }
    }
}

/// What the log recorded on the item, newest first. A step folds its output tail away.
#[component]
fn Timeline(events: Vec<ActivityEvent>, now: f64) -> Element {
    let mut all = use_signal(|| false);
    let entries = timeline(&events);
    let total = entries.len();
    let shown = if all() { total } else { total.min(SHOWN) };
    rsx! {
        section { class: "panel-block", aria_labelledby: "timeline-title",
            h3 { class: "panel-sec", id: "timeline-title", tabindex: "-1", "Activity" }
            if entries.is_empty() {
                p { class: "muted", "Nothing recorded on this item yet." }
            } else {
                ol { class: "tl",
                    for e in entries.into_iter().take(shown) {
                        li {
                            key: "{e.offset}",
                            class: "tl-entry",
                            "data-failed": if e.failed || e.refused.is_some() { Some("") } else { None },
                            div { class: "tl-head",
                                strong { "{e.title}" }
                                if e.refused.is_some() {
                                    span { class: "chip", "data-tone": "bad", "refused" }
                                } else if e.failed {
                                    span { class: "chip", "data-tone": "bad", "failed" }
                                }
                            }
                            p { class: "tl-meta",
                                "{e.who} · "
                                Ago { ms: e.at_ms, now }
                            }
                            if let Some(d) = &e.detail {
                                p { class: "tl-detail", "{d}" }
                            }
                            if let Some(out) = e.output.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                                details { class: "tl-output",
                                    summary { "Output tail" }
                                    pre { "{out}" }
                                }
                            }
                        }
                    }
                }
            }
            if total > SHOWN && !all() {
                button {
                    r#type: "button",
                    class: "btn small",
                    onclick: move |_| {
                        all.set(true);
                    },
                    "Show all {total}"
                }
            }
        }
    }
}

/// One row per attempt: how it ended, what it handed off, what it cost and whether a person
/// marked the summary, with a way into the decision replay.
#[component]
fn History(item: ItemRow, events: Vec<ActivityEvent>, story: Option<Story>, now: f64) -> Element {
    let rows = history(&events, &item);
    if rows.is_empty() {
        return rsx! {};
    }
    let decided: Vec<(u32, f64)> = story
        .iter()
        .flat_map(|s| s.groups.iter().flat_map(|g| &g.decisions))
        .map(|d| (d.attempt, d.offset))
        .collect();
    let total: f64 = rows.iter().map(|a| a.cost_micros).sum();
    let several = rows.len() > 1;
    rsx! {
        section { class: "panel-block", aria_labelledby: "history-title",
            h3 { class: "panel-sec", id: "history-title", "Attempts" }
            ol { class: "attempts",
                for a in rows {
                    li { key: "{a.attempt}", class: "attempt",
                        p {
                            strong { "Attempt {a.attempt}" }
                            span { class: "muted", " {a.by}, started " }
                            Ago { ms: a.started_ms, now }
                        }
                        p { "{a.outcome}" }
                        if let Some(s) = &a.summary {
                            p { span { class: "label", "Summary " } "{s}" }
                        }
                        p { class: "muted", "{attempt_facts(&a)}" }
                        if let Some(first) = decided.iter().filter(|(n, _)| *n == a.attempt).map(|(_, o)| *o).reduce(f64::min) {
                            button {
                                r#type: "button",
                                class: "btn small",
                                aria_label: "Decision replay of attempt {a.attempt}",
                                onclick: move |_| jump(&at_id(first)),
                                "Decision replay"
                            }
                        }
                    }
                }
            }
            if several {
                p { class: "muted", "Total cost {money(total)}" }
            }
        }
    }
}

fn attempt_facts(a: &crate::logic::activity::AttemptHistory) -> String {
    let mark = match a.accurate {
        None if a.outcome == "Finished" => "Summary not marked",
        None => "",
        Some(true) => "Summary marked accurate",
        Some(false) => "Summary marked not accurate",
    };
    let steps = format!(
        "{} {}{}",
        a.steps,
        if a.steps == 1 { "step" } else { "steps" },
        if a.failed_steps > 0 {
            format!(", {} failed", a.failed_steps)
        } else {
            String::new()
        }
    );
    [
        mark.to_string(),
        steps,
        format!("Cost {}", money(a.cost_micros)),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(". ")
}

/// What the root's request does to the structure, and a way to cover the links it adds: an
/// approval on this item, or a ruling when the item is a feature.
#[component]
fn StructureOf(item: ItemRow, s: crate::logic::structure::StructureRow) -> Element {
    use crate::logic::structure::{
        Link, approve_problem, approve_request, cover_text, link_text, ruling_request, summary,
    };
    let store: Store = use_context();
    let mut picked = use_signal(Vec::<Link>::new);
    let mut why = use_signal(String::new);
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let signed_in = app::signed_in(store).is_some();
    let busy = *sending.read();
    let line = summary(&s);
    let open = s.uncovered().count() > 0;
    let problem = approve_problem(&picked.read(), &why.read());
    // A ruling covers a link only on a feature's own root.
    let version = app::feature_page(store, &item.id).map(|f| f.version);
    let id = item.id.clone();
    let mut send = move |r: crate::logic::features::Request| {
        sending.set(true);
        said.set(None);
        spawn(async move {
            match app::feature_send(store, r).await {
                Ok(_) => {
                    picked.set(Vec::new());
                    why.set(String::new());
                    said.set(Some("Saved.".into()));
                }
                Err((w, _)) => said.set(Some(w)),
            }
            sending.set(false);
        });
    };
    let mut send_rule = send;
    let rule_id = id.clone();
    rsx! {
        section { class: "structure-of", aria_labelledby: "structure-of-title",
            h3 { class: "panel-sec", id: "structure-of-title", "Structure" }
            p { class: "note", "{line}" }
            if !s.edges.is_empty() {
                ul { class: "child-list structure-links",
                    for e in s.edges.clone() {
                        li { key: "{e.from}/{e.to}", "data-covered": "{e.covered}",
                            if e.covered || !signed_in {
                                span { class: "structure-link", "{link_text(&e.from, &e.to)}" }
                            } else {
                                label {
                                    input {
                                        r#type: "checkbox",
                                        disabled: busy,
                                        checked: picked.read().contains(&e.link()),
                                        onchange: {
                                            let l = e.link();
                                            move |ev: Event<FormData>| {
                                                let mut p = picked.write();
                                                p.retain(|x| *x != l);
                                                if ev.checked() {
                                                    p.push(l.clone());
                                                }
                                            }
                                        },
                                    }
                                    " "
                                    span { class: "structure-link", "{link_text(&e.from, &e.to)}" }
                                }
                            }
                            span { class: "child-holder", "{cover_text(&e)}" }
                        }
                    }
                }
            }
            if open && signed_in {
                label { class: "field",
                    span { class: "field-label", "Why these links should exist" }
                    textarea {
                        rows: "2",
                        maxlength: "1000",
                        disabled: busy,
                        value: "{why}",
                        oninput: move |ev: Event<FormData>| why.set(ev.value()),
                    }
                }
                div { class: "row",
                    button {
                        class: "btn small",
                        r#type: "button",
                        disabled: busy || problem.is_some(),
                        title: problem.unwrap_or("Cover the ticked links on this item"),
                        onclick: move |_| send(approve_request(&id, &picked.read(), &why.read())),
                        "Approve links"
                    }
                    if let Some(v) = version {
                        button {
                            class: "btn small",
                            r#type: "button",
                            disabled: busy || problem.is_some(),
                            title: problem.unwrap_or("Commit a ruling of this feature that names the ticked links"),
                            onclick: move |_| send_rule(ruling_request(&rule_id, v, &picked.read(), &why.read())),
                            "Rule on them"
                        }
                    }
                }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}

/// The incidents a person named this merged root the cause of.
#[component]
fn IncidentsOf(item: ItemRow) -> Element {
    let store: Store = use_context();
    let lines = store
        .snap
        .read()
        .as_ref()
        .map(|s| crate::logic::incidents::item_lines(&item.incidents, &s.incidents))
        .unwrap_or_default();
    rsx! {
        section { class: "incidents-of", aria_labelledby: "incidents-of-title",
            h3 { class: "panel-sec", id: "incidents-of-title", "Caused incidents" }
            ul { class: "child-list",
                for l in lines {
                    li { "{l}" }
                }
            }
        }
    }
}

/// A retro: what opened it, what its signals said (review comments as quotes with a link to
/// where each was said), and the change its holder proposed, which a person accepts or rejects.
#[component]
fn RetroOf(item: ItemRow, r: crate::logic::retro::RetroRow) -> Element {
    use crate::logic::retro::{
        accept_effect, accept_request, change, parse_read, refusal, reject_request, summary,
    };
    let store: Store = use_context();
    let mut reason = use_signal(String::new);
    let mut sending = use_signal(|| false);
    let mut said = use_signal(|| None::<String>);
    let read_id = item.id.clone();
    let source = item.source.clone();
    // Read again once the retro's signals or proposal change.
    let stamp = (r.signals, r.proposal.is_some(), r.decided);
    let read = use_resource(use_reactive!(|stamp| {
        let id = read_id.clone();
        let source = source.clone();
        let _ = stamp;
        async move {
            app::retro_read(store, id)
                .await
                .map(|v| parse_read(&v, source.as_deref()))
        }
    }));
    let signed_in = app::signed_in(store).is_some();
    let busy = *sending.read();
    let can_decide = signed_in && r.open_proposal(item.holder.is_some());
    let proposed = r.proposal.as_ref().and_then(change);
    let effect = r.proposal.as_ref().map(accept_effect);
    let decided = match r.decided {
        Some(true) => Some("You accepted this change."),
        Some(false) => Some("You rejected this change."),
        None => None,
    };
    let mut send = move |req: crate::logic::features::Request| {
        sending.set(true);
        said.set(None);
        spawn(async move {
            match app::feature_send(store, req).await {
                Ok(_) => said.set(Some("Saved.".into())),
                Err((w, body)) => {
                    let why = body["why"].as_str().and_then(refusal);
                    said.set(Some(why.map_or(w, str::to_owned)));
                }
            }
            sending.set(false);
        });
    };
    let mut send_reject = send;
    let accept_id = item.id.clone();
    let reject_id = item.id.clone();
    let line = summary(&r);
    rsx! {
        section { class: "retro-of", aria_labelledby: "retro-of-title",
            h3 { class: "panel-sec", id: "retro-of-title", "Retro" }
            p { class: "note", "{line}" }
            match read.read().clone() {
                None => rsx! { p { class: "muted", "Reading what the signals said\u{2026}" } },
                Some(Err(why)) => rsx! { p { class: "muted", "{why}" } },
                Some(Ok(got)) => rsx! {
                    if let Some(why) = got.why.clone() {
                        p { span { class: "muted", "Why: " } "{why}" }
                    }
                    ul { class: "retro-said",
                        for (n, s) in got.said.iter().enumerate() {
                            li { key: "{n}",
                                if let Some(t) = &s.text {
                                    p { class: "retro-text", "{t}" }
                                }
                                for q in s.quotes.iter() {
                                    blockquote { key: "{q.id}", class: "retro-quote",
                                        p { "{q.body}" }
                                        footer { class: "muted",
                                            if let Some(place) = &q.place {
                                                span { class: "retro-place", "{place}" }
                                                " "
                                            }
                                            if let Some(href) = &q.link {
                                                a { href: "{href}", target: "_blank", rel: "noopener", "Where it was said" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if got.gone > 0 {
                        p { class: "muted",
                            "{got.gone} older record"
                            if got.gone == 1 { " is" } else { "s are" }
                            " no longer on the log."
                        }
                    }
                },
            }
            if let Some(c) = proposed {
                div { class: "retro-change",
                    h4 { class: "retro-change-title", "{c.heading}" }
                    if !c.facts.is_empty() {
                        dl { class: "retro-facts",
                            for (k, v) in c.facts.iter() {
                                dt { key: "{k}", "{k}" }
                                dd { "{v}" }
                            }
                        }
                    }
                    if let Some(t) = &c.text {
                        pre { class: "retro-change-text", "{t}" }
                    }
                    if let Some(d) = decided {
                        p { class: "note", "{d}" }
                    } else if let Some(e) = effect {
                        p { class: "muted", "{e}" }
                    }
                }
            } else if r.decided.is_none() {
                p { class: "muted", "No change proposed yet." }
            }
            if can_decide {
                label { class: "field",
                    span { class: "field-label", "Why not (for a reject, optional)" }
                    input {
                        r#type: "text",
                        maxlength: "500",
                        disabled: busy,
                        value: "{reason}",
                        oninput: move |ev: Event<FormData>| reason.set(ev.value()),
                    }
                }
                div { class: "row",
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        disabled: busy,
                        onclick: move |_| send(accept_request(&accept_id)),
                        "Accept change"
                    }
                    button {
                        class: "btn small",
                        r#type: "button",
                        disabled: busy,
                        title: "Turn the proposal down and close the retro",
                        onclick: move |_| send_reject(reject_request(&reject_id, &reason.read())),
                        "Reject"
                    }
                }
            }
            p { class: "note", role: "status", "{said.read().clone().unwrap_or_default()}" }
        }
    }
}
