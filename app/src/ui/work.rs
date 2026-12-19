//! All work and Blocked: the bar of search, layout, grouping and filters, then the items as a
//! grouped list or a board of stage columns, with swimlanes when the board is grouped. Every
//! line on a row or card is worded in `logic`; this file only lays them out.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use dioxus::prelude::*;

use super::{NoLog, Top};
use crate::app::{self, Conn, Overlay, Store};
use crate::logic::card::{
    ChildSummary, child_index, chip_text, holds_up_text, initials, lead, pr_waits_text, properties,
    reason_line, related_line, summarize, triage_chip, waits_on, working_line,
};
use crate::logic::group_by::{GROUP_KEYS, NO_GROUP, effective_group};
use crate::logic::list::{Group, Lane, in_scope, swimlanes, visible};
use crate::logic::metrics::{AgeTone, age_text, baselines, column_stats};
use crate::logic::overlap::flag_text;
use crate::logic::stages::stage_label;
use crate::logic::views::{
    Facet, Layout, View, active_count, facet_value_label, facets, same_view, set_filter, summary,
};
use crate::model::ItemRow;

/// What one row or card shows, worded once per render.
#[derive(Clone, Debug, PartialEq)]
pub struct CardData {
    pub id: String,
    pub lead: String,
    pub title: String,
    /// Why it needs a person, the agent working it, or why it is not moving.
    pub waits: String,
    pub working: Option<String>,
    pub props: Vec<String>,
    pub pr: Option<&'static str>,
    pub holds: Option<String>,
    pub flag: String,
    pub triage: Option<String>,
    pub assignee: Option<String>,
    pub related: Option<String>,
    pub age: Option<(String, Option<AgeTone>)>,
    pub kids: Option<ChildSummary>,
}

/// The lines every row and card are drawn from, built once per render.
struct Words<'a> {
    items: &'a [ItemRow],
    kids: BTreeMap<String, Vec<ItemRow>>,
    blocked: BTreeMap<String, String>,
    overlaps: &'a crate::logic::overlap::Overlaps,
    base: crate::logic::metrics::Baselines,
    now: f64,
    nest: bool,
}

impl Words<'_> {
    fn card(&self, i: &ItemRow) -> CardData {
        let working = working_line(i, self.now);
        let reason = reason_line(i, self.blocked.get(&i.id).map(String::as_str));
        CardData {
            id: i.id.clone(),
            lead: lead(i),
            title: i.title.clone(),
            waits: if i.needs.is_none() {
                working.clone().unwrap_or_else(|| reason.clone())
            } else {
                reason
            },
            working,
            props: properties(i, Some(self.now)),
            pr: pr_waits_text(i),
            holds: holds_up_text(i),
            flag: flag_text(self.overlaps.get(&i.id)),
            triage: triage_chip(i),
            assignee: i.assignee_person().map(str::to_string),
            related: related_line(i, self.items, 3),
            age: age_text(i, self.now, self.base.get(&i.stage)),
            kids: self
                .nest
                .then(|| self.kids.get(&i.id).map(|k| summarize(k)))
                .flatten(),
        }
    }
}

/// The list's title: a saved view's name when the page shows one, else the view's.
fn view_title(store: Store) -> String {
    let spec = store.spec.read();
    store
        .saved
        .read()
        .iter()
        .find(|v| same_view(&spec, &crate::logic::views::decode_spec(&v.search)))
        .map_or_else(|| spec.view.label().to_string(), |v| v.name.clone())
}

#[component]
pub fn Work() -> Element {
    let store: Store = use_context();
    let conn = store.conn.read().clone();
    let title = view_title(store);
    let Some(s) = store.snap.read().clone() else {
        let waiting = matches!(
            conn,
            Conn::Loading { .. } | Conn::Retrying { .. } | Conn::Live | Conn::Fixture
        );
        return rsx! {
            Top { title, sub: if waiting { "Reading the log." } else { "No log to show yet." } }
            if !waiting {
                NoLog { conn }
            }
        };
    };
    let look = app::Look::read(store);
    let spec = look.spec.clone();
    let child_cards = look.child_cards;
    let shown = app::shown(&s, &look);
    let scoped = in_scope(&shown);
    let groups = visible(&shown);
    let lanes = swimlanes(&shown);
    let count: usize = groups.iter().map(|g| g.items.len()).sum();
    let parts: Vec<String> = [
        (!spec.query.trim().is_empty()).then(|| format!("search “{}”", spec.query.trim())),
        (!spec.filters.is_empty()).then(|| summary(&spec.filters)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let sub = if parts.is_empty() {
        match spec.view {
            View::Blocked => "Items a link or a prerequisite holds back.".to_string(),
            View::Inbox => "What waits on a person, oldest first.".to_string(),
            _ => format!(
                "{} in the log.",
                crate::logic::plural(scoped.len(), "item", "items")
            ),
        }
    } else {
        format!("Showing {count} of {}: {}", scoped.len(), parts.join(", "))
    };
    let words = Words {
        items: &s.items,
        kids: child_index(&s.items),
        blocked: s
            .blocked
            .iter()
            .map(|b| (b.id.clone(), waits_on(b)))
            .collect(),
        overlaps: &s.overlaps,
        base: baselines(&s.stage_times),
        now: *store.now.read(),
        nest: !child_cards,
    };
    let body = if s.items.is_empty() {
        rsx! { Empty { title: "No work yet", body: "Items appear here as the tracker imports issues from its sources." } }
    } else if spec.view == View::Inbox && scoped.is_empty() {
        match look.kind {
            Some(k) => {
                rsx! { Empty { title: "No {k.label().to_lowercase()} waiting", body: "Pick another kind, or show all of Needs you." } }
            }
            None => {
                rsx! { Empty { title: "Nothing needs you", body: "An item shows here when an agent asks a question, a check fails, or work runs out of budget or tries." } }
            }
        }
    } else if spec.view == View::Blocked && scoped.is_empty() {
        rsx! { Empty { title: "Nothing is blocked", body: "An item shows here while a link or a prerequisite holds it back." } }
    } else if groups.is_empty() {
        rsx! { NoMatch { query: spec.query.clone(), filtered: active_count(&spec.filters) > 0 } }
    } else if spec.layout == Layout::Board && spec.view != View::Inbox {
        let stats: Vec<(String, Option<String>)> = groups
            .iter()
            .map(|g| {
                (
                    g.stage.clone(),
                    column_stats(&g.stage, &g.items, words.now, words.base.get(&g.stage)),
                )
            })
            .collect();
        let cards: BTreeMap<String, CardData> = groups
            .iter()
            .flat_map(|g| g.items.iter())
            .map(|i| (i.id.clone(), words.card(i)))
            .collect();
        rsx! { Board { columns: groups.clone(), lanes: lanes.clone(), cards: Rc::new(cards), stats } }
    } else {
        let cards: BTreeMap<String, CardData> = groups
            .iter()
            .filter(|g| !g.collapsed)
            .flat_map(|g| g.items.iter())
            .map(|i| (i.id.clone(), words.card(i)))
            .collect();
        rsx! { List { groups: groups.clone(), cards: Rc::new(cards) } }
    };
    rsx! {
        Top { title, sub }
        Toolbar { scoped: Rc::new(scoped) }
        h2 { class: "sr-only", id: "work-title", "Work list" }
        section { class: "work", aria_labelledby: "work-title", {body} }
        if spec.view == View::Inbox {
            super::inbox::IncidentsWaiting {}
            super::inbox::Elsewhere {}
            super::inbox::AnsweredList {}
        }
    }
}

#[component]
fn Empty(title: String, body: String) -> Element {
    rsx! {
        section { class: "surface later",
            p { class: "title", "{title}" }
            p { class: "note", "{body}" }
        }
    }
}

#[component]
fn NoMatch(query: String, filtered: bool) -> Element {
    let store: Store = use_context();
    let what = if query.is_empty() {
        "these filters".to_string()
    } else {
        format!("“{query}”")
    };
    let body = if filtered {
        "Search looks at item ids and titles, inside the filters."
    } else {
        "Search looks at item ids and titles."
    };
    rsx! {
        section { class: "surface later",
            p { class: "title", "Nothing matches {what}" }
            p { class: "note", "{body}" }
            div { class: "btns",
                if !query.is_empty() {
                    button { r#type: "button", class: "btn", onclick: move |_| app::change_spec(store, |v| v.query.clear()), "Clear search" }
                }
                if filtered {
                    button { r#type: "button", class: "btn", onclick: move |_| app::change_spec(store, |v| v.filters.clear()), "Clear filters" }
                }
            }
        }
    }
}

/// Search, list or board, child cards, group by, one select per recorded facet, and Save view.
#[component]
fn Toolbar(scoped: Rc<Vec<ItemRow>>) -> Element {
    let mut store: Store = use_context();
    let spec = store.spec.read().clone();
    let by = effective_group(spec.view, spec.group.as_deref());
    let offered = facets(&scoped, &spec.filters);
    let child_cards = *store.child_cards.read();
    let mut open = use_signal(|| false);
    let extra =
        spec.filters.len() + usize::from(spec.group.as_deref().is_some_and(|g| g != NO_GROUP));
    let mac = crate::net::on_mac();
    let chord = |id: &str| {
        crate::logic::keys::display_chord(crate::logic::keys::chord_for(id), mac).join(" ")
    };
    let on_board = spec.layout == Layout::Board && spec.view != View::Inbox;
    let inbox = spec.view == View::Inbox;
    rsx! {
        div { class: "toolbar", "data-open": if *open.read() { Some("") } else { None },
            label { class: "search",
                span { class: "sr-only", "Search items by id or title" }
                input {
                    id: "search",
                    r#type: "search",
                    placeholder: "Search",
                    autocomplete: "off",
                    value: "{spec.query}",
                    onfocus: move |_| super::palette::typing(store, true),
                    onblur: move |_| super::palette::typing(store, false),
                    oninput: move |e| {
                        let q = e.value();
                        app::change_spec(store, |v| v.query = q);
                    },
                }
                kbd { "{chord(\"search\")}" }
            }
            if inbox {
                super::inbox::Kinds {}
            } else {
                LayoutChips { layout: spec.layout, child_cards }
            }
            button {
                r#type: "button",
                class: "chip filter-toggle",
                "aria-expanded": "{open}",
                onclick: move |_| {
                    let was = *open.peek();
                    open.set(!was);
                },
                if extra > 0 { "Filters ({extra})" } else { "Filters" }
            }
            div { class: "filters", role: "group", aria_label: "Filters",
                label {
                    class: "select",
                    title: if on_board { "On the board, each group is a row of cards under the stage columns." } else { "" },
                    span { "Group by" }
                    select {
                        id: "group-by",
                        onfocus: move |_| super::palette::typing(store, true),
                        onblur: move |_| super::palette::typing(store, false),
                        onchange: move |e| {
                            let g = e.value();
                            app::change_spec(store, |v| v.group = Some(g));
                            app::settle(store);
                        },
                        option { value: NO_GROUP, selected: by == NO_GROUP, "None" }
                        for k in GROUP_KEYS {
                            option { value: k.id, selected: by == k.id, "{k.label}" }
                        }
                    }
                }
                for f in offered {
                    FacetSelect {
                        facet: f.facet,
                        values: f.values.clone(),
                        current: spec.filters.get(&f.facet).cloned(),
                    }
                }
            }
            div { class: "toolbar-end",
                if !spec.filters.is_empty() {
                    button { r#type: "button", class: "btn ghost", onclick: move |_| app::change_spec(store, |v| v.filters.clear()), "Clear filters" }
                }
                button { r#type: "button", class: "btn", id: "save-view", onclick: move |_| store.overlay.set(Overlay::SaveView(None)), "Save view" }
            }
        }
    }
}

/// List or board, and child cards: not on Needs you, which is one list, oldest first.
#[component]
fn LayoutChips(layout: Layout, child_cards: bool) -> Element {
    let store: Store = use_context();
    let spec_layout = layout;
    rsx! {
            div { class: "chips", role: "group", aria_label: "Layout",
                for (layout , label) in [(Layout::List, "List"), (Layout::Board, "Board")] {
                    button {
                        r#type: "button",
                        class: "chip",
                        "data-on": if spec_layout == layout { Some("") } else { None },
                        "aria-pressed": "{spec_layout == layout}",
                        onclick: move |_| app::change_spec(store, |v| v.layout = layout),
                        "{label}"
                    }
                }
            }
            button {
                r#type: "button",
                class: "chip",
                "data-on": if child_cards { Some("") } else { None },
                "aria-pressed": "{child_cards}",
                onclick: move |_| toggle_child_cards(store),
                "Child cards"
            }
    }
}

pub fn toggle_child_cards(mut store: Store) {
    let next = !*store.child_cards.peek();
    crate::net::local_set(app::CHILDREN_KEY, if next { "cards" } else { "nested" });
    store.child_cards.set(next);
    app::settle(store);
}

#[component]
fn FacetSelect(facet: Facet, values: Vec<(String, usize)>, current: Option<String>) -> Element {
    let store: Store = use_context();
    let mut options: Vec<(String, String)> = values
        .iter()
        .map(|(v, n)| (v.clone(), format!("{} ({n})", facet_value_label(facet, v))))
        .collect();
    // A filter from a link may name a value no item has now; it stays so it can be cleared.
    if let Some(c) = &current
        && !values.iter().any(|(v, _)| v == c)
    {
        options.push((c.clone(), format!("{} (0)", facet_value_label(facet, c))));
    }
    let id = format!("filter-{}", facet.key());
    rsx! {
        label { class: "select",
            span { "{facet.label()}" }
            select {
                id,
                "data-facet": facet.key(),
                onfocus: move |_| super::palette::typing(store, true),
                onblur: move |_| super::palette::typing(store, false),
                onchange: move |e| {
                    let v = e.value();
                    app::change_spec(store, |s| {
                        s.filters = set_filter(&s.filters, facet, (!v.is_empty()).then_some(v.as_str()));
                    });
                },
                option { value: "", selected: current.is_none(), "Any" }
                for (v , text) in options {
                    option { value: "{v}", selected: current.as_deref() == Some(v.as_str()), "{text}" }
                }
            }
        }
    }
}

/// The selected row or card takes the focus when the keys moved the selection, so a screen
/// reader follows it and the page scrolls to it.
fn use_follow_focus(id: &str) -> Signal<Option<Rc<MountedData>>> {
    let store: Store = use_context();
    let el = use_signal(|| None::<Rc<MountedData>>);
    let id = id.to_string();
    use_effect(move || {
        let want =
            store.selected.read().as_deref() == Some(id.as_str()) && *store.focus_rows.read();
        if want && let Some(e) = el.peek().clone() {
            spawn(async move {
                let _ = e.set_focus(true).await;
                let _ = e
                    .scroll_to_with_options(ScrollToOptions {
                        behavior: ScrollBehavior::Instant,
                        vertical: ScrollLogicalPosition::Nearest,
                        horizontal: ScrollLogicalPosition::Nearest,
                    })
                    .await;
            });
        }
    });
    el
}

/// Selects the row a click or Tab landed on. A focus the keys moved there already selected it.
fn select(mut store: Store, id: &str) {
    if store.selected.peek().as_deref() != Some(id) {
        store.selected.set(Some(id.to_string()));
    }
}

#[component]
fn List(groups: Vec<Group>, cards: Rc<BTreeMap<String, CardData>>) -> Element {
    rsx! {
        for g in groups {
            GroupSection { key: "{g.stage}", group: g, cards: cards.clone() }
        }
    }
}

/// An id an element can use, from a value with any characters in it.
fn slug(v: &str) -> String {
    v.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_string()
            } else {
                format!("_{:x}", c as u32)
            }
        })
        .collect()
}

#[component]
fn GroupSection(group: Group, cards: Rc<BTreeMap<String, CardData>>) -> Element {
    let store: Store = use_context();
    let heading = format!("group-{}", slug(&group.stage));
    let count = group.items.len();
    let toggle = group.toggle.clone();
    rsx! {
        section {
            class: "surface wgroup",
            aria_labelledby: if group.label.is_empty() { None } else { Some(heading.clone()) },
            aria_label: if group.label.is_empty() { Some("Work") } else { None },
            if let Some(key) = toggle {
                h2 { class: "wgroup-title", id: "{heading}",
                    button {
                        r#type: "button",
                        class: "group-toggle",
                        "data-toggle": "{key}",
                        "aria-expanded": "{!group.collapsed}",
                        onclick: move |_| toggle_group(store, &key),
                        span { class: "chevron", aria_hidden: "true", if group.collapsed { "▸" } else { "▾" } }
                        span { "{group.label}" }
                        span { class: "count", "{count}" }
                    }
                }
            } else if !group.label.is_empty() {
                h2 { class: "wgroup-title", id: "{heading}",
                    span { "{group.label}" }
                    span { class: "count", "{count}" }
                }
            }
            if !group.collapsed {
                ul { class: "wrows",
                    for i in group.items.iter() {
                        if let Some(c) = cards.get(&i.id) {
                            Row { key: "{i.id}", card: c.clone() }
                        }
                    }
                }
            }
        }
    }
}

/// Folds a group or a lane away, or opens it, and moves a selection it hid.
pub fn toggle_group(mut store: Store, key: &str) {
    let mut c = store.collapsed.peek().clone();
    if let Some(at) = c.iter().position(|k| k == key) {
        c.remove(at);
    } else {
        c.push(key.to_string());
    }
    store.collapsed.set(c);
    app::settle(store);
}

/// Folds every group the page shows, or opens them, keeping what other views folded.
pub fn collapse_all(mut store: Store, fold: bool) {
    let keys: Vec<String> = {
        let snap = store.snap.peek();
        let Some(s) = snap.as_ref() else { return };
        let look = app::Look::peek(store);
        visible(&app::shown(s, &look))
            .into_iter()
            .filter_map(|g| g.toggle)
            .collect()
    };
    let mut rest: Vec<String> = store
        .collapsed
        .peek()
        .iter()
        .filter(|k| !keys.contains(k))
        .cloned()
        .collect();
    if fold {
        rest.extend(keys);
    }
    store.collapsed.set(rest);
    app::settle(store);
}

#[component]
fn Row(card: CardData) -> Element {
    let store: Store = use_context();
    let mut el = use_follow_focus(&card.id);
    let selected = store.selected.read().as_deref() == Some(card.id.as_str());
    let id = card.id.clone();
    let id2 = card.id.clone();
    let props = card.props.join(", ");
    let marked = store.marked.read().contains(&card.id);
    let inbox = store.spec.read().view == View::Inbox;
    let mid = card.id.clone();
    let kid = card.id.clone();
    let row_item = store
        .snap
        .read()
        .as_ref()
        .filter(|_| inbox)
        .and_then(|s| s.items.iter().find(|i| i.id == card.id).cloned());
    rsx! {
        li {
            class: if inbox { "wrow-item inbox-item" } else { "wrow-item" },
            "data-id": "{card.id}",
            "data-marked": if marked { Some("") } else { None },
            onkeydown: move |e| super::inbox::digit(store, &kid, e),
            // Beside the row's button, not in it: a control cannot sit inside a button. Out of
            // the Tab order so Tab still moves row to row; X marks from the keyboard.
            input {
                r#type: "checkbox",
                class: "row-mark",
                "data-mark": "{card.id}",
                tabindex: "-1",
                aria_label: "Select {card.id}",
                checked: marked,
                onchange: move |_| app::toggle_mark(store, &mid),
            }
            button {
                r#type: "button",
                class: "wrow",
                "data-id": "{card.id}",
                "data-selected": if selected { Some("") } else { None },
                "aria-current": if selected { Some("true") } else { None },
                onmounted: move |e| el.set(Some(e.data())),
                onfocus: move |_| select(store, &id),
                onclick: move |_| app::open_item(store, Some(id2.clone())),
                span { class: "wrow-lead", "{card.lead}" }
                span { class: "wrow-title", "{card.title}" }
                span { class: "wrow-meta",
                    if !card.waits.is_empty() {
                        span { class: "wrow-waits", "{card.waits}" }
                    }
                    if !props.is_empty() {
                        span { class: "wrow-props", "{props}" }
                    }
                }
                Badges { card: card.clone() }
            }
            if let Some(k) = card.kids.clone() {
                ChildStrip { root: card.id.clone(), kids: k }
            }
            if let Some(item) = row_item {
                super::inbox::Strip { item }
            }
        }
    }
}

/// The chips at a row's or card's end: the request's state, what it holds up, overlapping
/// files, the triage child and the assignee. Each says its state in words.
#[component]
fn Badges(card: CardData) -> Element {
    let store: Store = use_context();
    // The open sub-task list shows the triage row itself.
    let covered = store.expanded.read().contains(&card.id)
        && card
            .kids
            .as_ref()
            .is_some_and(|k| k.kids.iter().any(|c| c.work.as_deref() == Some("triage")));
    rsx! {
        span { class: "badges",
            if let Some(p) = card.pr {
                span { class: "chip", "data-tone": "watch", "{p}" }
            }
            if let Some(h) = &card.holds {
                span { class: "chip", "data-tone": "bad", "{h}" }
            }
            if !card.flag.is_empty() {
                span { class: "chip", "data-tone": "watch", "{card.flag}" }
            }
            if let Some(t) = card.triage.as_ref().filter(|_| !covered) {
                span { class: "chip", "{t}" }
            }
            if let Some(who) = &card.assignee {
                span { class: "who", title: "Assigned to {who}", aria_label: "Assigned to {who}", "{initials(who)}" }
            }
        }
    }
}

/// The chip under a root that opens its sub-tasks: kind, state and who holds each.
#[component]
fn ChildStrip(root: String, kids: ChildSummary) -> Element {
    let mut store: Store = use_context();
    let open = store.expanded.read().contains(&root);
    let list = format!("children-{}", slug(&root));
    let r = root.clone();
    rsx! {
        div { class: "child-strip",
            button {
                r#type: "button",
                class: "chip",
                "aria-expanded": "{open}",
                "aria-controls": "{list}",
                onclick: move |_| {
                    let mut e = store.expanded.peek().clone();
                    if let Some(at) = e.iter().position(|x| *x == r) {
                        e.remove(at);
                    } else {
                        e.push(r.clone());
                    }
                    store.expanded.set(e);
                },
                span { aria_hidden: "true", if open { "▾" } else { "▸" } }
                "{chip_text(&kids)}"
            }
            if open {
                ul { class: "child-list", id: "{list}",
                    for k in kids.kids.iter() {
                        li { key: "{k.id}",
                            ChildItem { child: k.clone() }
                        }
                    }
                }
            }
        }
    }
}

/// A child in the strip's list: a press opens it in the panel.
#[component]
fn ChildItem(child: ItemRow) -> Element {
    let store: Store = use_context();
    let id = child.id.clone();
    rsx! {
        button {
            r#type: "button",
            class: "child-item",
            "data-id": "{child.id}",
            title: "{lead(&child)} {child.title}",
            onclick: move |_| app::open_item(store, Some(id.clone())),
            span { class: "child-kind",
                if let Some(w) = &child.work {
                    "{capitalize(w)}"
                } else {
                    "{child.title}"
                }
            }
            span { class: "chip", "{stage_label(&child.stage)}" }
            if let Some(h) = &child.holder {
                span { class: "child-holder", "{h}" }
            }
        }
    }
}

pub(super) fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// The board: one column per stage, or lanes of the same columns when it is grouped. Each
/// column is one Tab stop; j, k, h and l move within and across.
#[component]
fn Board(
    columns: Vec<Group>,
    lanes: Option<Vec<Lane>>,
    cards: Rc<BTreeMap<String, CardData>>,
    stats: Vec<(String, Option<String>)>,
) -> Element {
    let store: Store = use_context();
    let selected = store.selected.read().clone();
    // One Tab stop per column, across lanes: the selected card in it, else its first drawn card.
    let mut stops: BTreeSet<String> = BTreeSet::new();
    let mut by_column: BTreeMap<String, Vec<&ItemRow>> = BTreeMap::new();
    for g in columns.iter().filter(|g| !g.collapsed) {
        by_column
            .entry(g.column.clone().unwrap_or_else(|| g.stage.clone()))
            .or_default()
            .extend(g.items.iter());
    }
    for items in by_column.values() {
        let stop = items
            .iter()
            .find(|i| Some(&i.id) == selected.as_ref())
            .or(items.first())
            .map(|i| i.id.clone());
        stops.extend(stop);
    }
    let stops = Rc::new(stops);
    match lanes {
        Some(lanes) => rsx! {
            div { class: "board lanes",
                for l in lanes {
                    LaneSection { key: "{l.value}", lane: l, cards: cards.clone(), stops: stops.clone() }
                }
            }
        },
        None => rsx! {
            div { class: "board",
                for g in columns {
                    Column {
                        key: "{g.stage}",
                        title: g.label.clone(),
                        stats: stats.iter().find(|(s, _)| *s == g.stage).and_then(|(_, t)| t.clone()),
                        group: g,
                        cards: cards.clone(),
                        stops: stops.clone(),
                        lane: false,
                    }
                }
            }
        },
    }
}

#[component]
fn LaneSection(
    lane: Lane,
    cards: Rc<BTreeMap<String, CardData>>,
    stops: Rc<BTreeSet<String>>,
) -> Element {
    let store: Store = use_context();
    let id = format!("lane-{}", slug(&lane.value));
    let n: usize = lane.cells.iter().map(|c| c.items.len()).sum();
    let key = lane.toggle.clone();
    rsx! {
        section { class: "lane", aria_labelledby: "{id}",
            h2 { class: "wgroup-title", id: "{id}",
                button {
                    r#type: "button",
                    class: "group-toggle",
                    "data-toggle": "{key}",
                    "aria-expanded": "{!lane.collapsed}",
                    onclick: move |_| toggle_group(store, &key),
                    span { class: "chevron", aria_hidden: "true", if lane.collapsed { "▸" } else { "▾" } }
                    span { "{lane.label}" }
                    span { class: "count", "{n}" }
                }
            }
            if !lane.collapsed {
                div { class: "lane-cells",
                    for c in lane.cells {
                        Column {
                            key: "{c.stage}",
                            title: stage_label(c.column.as_deref().unwrap_or_default()),
                            stats: None,
                            group: c,
                            cards: cards.clone(),
                            stops: stops.clone(),
                            lane: true,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Column(
    title: String,
    stats: Option<String>,
    group: Group,
    cards: Rc<BTreeMap<String, CardData>>,
    stops: Rc<BTreeSet<String>>,
    lane: bool,
) -> Element {
    let id = format!("column-{}", slug(&group.stage));
    let n = group.items.len();
    rsx! {
        section {
            class: "col",
            "data-empty": if n == 0 { Some("") } else { None },
            aria_labelledby: if lane { None } else { Some(id.clone()) },
            aria_label: if lane { Some(group.label.clone()) } else { None },
            h3 { class: "col-title", id: "{id}",
                span { "{title}" }
                span { class: "count", "{n}" }
            }
            if let Some(t) = stats {
                p { class: "col-stats", "{t}" }
            }
            if n > 0 || !lane {
                ul { class: "cards",
                    for i in group.items.iter() {
                        if let Some(c) = cards.get(&i.id) {
                            Card { key: "{i.id}", card: c.clone(), stop: stops.contains(&i.id) }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Card(card: CardData, stop: bool) -> Element {
    let store: Store = use_context();
    let mut el = use_follow_focus(&card.id);
    let selected = store.selected.read().as_deref() == Some(card.id.as_str());
    let id = card.id.clone();
    let id2 = card.id.clone();
    let props = card.props.join(" · ");
    let marked = store.marked.read().contains(&card.id);
    rsx! {
        li {
            button {
                r#type: "button",
                class: "card",
                "data-marked": if marked { Some("") } else { None },
                "data-id": "{card.id}",
                tabindex: if stop { "0" } else { "-1" },
                "data-selected": if selected { Some("") } else { None },
                "aria-current": if selected { Some("true") } else { None },
                onmounted: move |e| el.set(Some(e.data())),
                onfocus: move |_| select(store, &id),
                onclick: move |_| app::open_item(store, Some(id2.clone())),
                span { class: "card-lead", "{card.lead}" }
                span { class: "card-title", "{card.title}" }
                if let Some(w) = &card.working {
                    span { class: "card-line", "{w}" }
                }
                if !props.is_empty() {
                    span { class: "card-line", "{props}" }
                }
                if let Some((text, tone)) = &card.age {
                    span { class: "card-age", "data-tone": tone.map(|t| t.name()), "{text}" }
                }
                if card.working.is_none() && !card.waits.is_empty() {
                    span { class: "card-line", "{card.waits}" }
                }
                if let Some(r) = &card.related {
                    span { class: "card-line", "{r}" }
                }
                if marked {
                    span { class: "chip card-mark", "Selected" }
                }
                Badges { card: card.clone() }
            }
            if let Some(k) = card.kids.clone() {
                ChildStrip { root: card.id.clone(), kids: k }
            }
        }
    }
}
