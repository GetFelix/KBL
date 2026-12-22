//! The keys, and what sits over the page: the command palette, the list of shortcuts and the
//! saved-view dialog. From `palette-view.ts`, `help-view.ts`, `view-dialog.ts` and the key
//! handling in `main.ts`. Only the commands this app carries out are listed; the rest come with
//! the parts that add them.

use dioxus::prelude::*;

use super::work;
use crate::app::{self, ConfirmKind, Overlay, Store, WriteDialog};
use crate::logic::features::{light_word, sort_rows};
use crate::logic::group_by::{GROUP_KEYS, NO_GROUP, effective_group, group_label};
use crate::logic::home::{stop_request, stoppable_repos};
use crate::logic::keys::{
    COMMANDS, KeyPress, SEQUENCE_MS, command, command_for, display_chord, sequence_command,
    starts_sequence,
};
use crate::logic::list::{
    Direction, Edge, board_edge, in_scope, lane_edge, move_board, move_by, move_lanes,
    selection_for, shown_rows, swimlanes, visible,
};
use crate::logic::palette::{Entry, rank};
use crate::logic::stages::stage_label;
use crate::logic::views::{
    Facet, Layout, View, ViewSpec, decode_spec, delete_view, facet_value_label, facets,
    name_problem, rename_view, save_view, set_filter, summary,
};
use crate::logic::writes::{
    ASSIGN_FORMAT, FLAG_FORMAT, LINE_FORMAT, MAX_LINE_REASON, NEEDS_FORMAT, WriteKind, can,
    log_takes,
};
use crate::net;

/// The commands this app carries out. Others in the list wait for later parts.
pub const HANDLED: &[&str] = &[
    "palette",
    "help",
    "search",
    "next",
    "previous",
    "first",
    "last",
    "left",
    "right",
    "open",
    "close",
    "stopLine",
    "view-home",
    "view-all",
    "view-inbox",
    "view-blocked",
    "view-features",
    "metrics",
    "spend",
    "prices",
    "workers",
    "sources",
    "layout",
    "filter",
    "groupBy",
    "collapseGroups",
    "expandGroups",
    "clearFilters",
    "saveView",
    "children",
    "density",
    "theme",
    "accent",
    "goFeature",
    "commitDecision",
    "publishSpec",
    "proposeDecision",
    "accept",
    "closeItems",
    "flag",
    "unflag",
    "assign",
    "needs",
    "redo",
    "undo",
    "signIn",
    "mark",
    "markAll",
    "clearMarks",
    "featureGraph",
    "linkProposals",
    "flowcharts",
    "docSave",
    "docMode",
    "docProblem",
    "docProblems",
    "docDiscard",
    "docLeave",
    "docLink",
];

/// Commands only the open editor offers; it carries them out itself.
const EDITOR: [&str; 7] = [
    "docSave",
    "docMode",
    "docProblem",
    "docProblems",
    "docDiscard",
    "docLeave",
    "docLink",
];

/// Commands only a feature's page offers.
const FEATURE_PAGE: [&str; 6] = [
    "commitDecision",
    "publishSpec",
    "proposeDecision",
    "featureGraph",
    "linkProposals",
    "flowcharts",
];

/// True when a feature's page is open.
fn on_feature_page(store: Store) -> bool {
    *store.view.peek() == View::Features && store.feature.peek().is_some()
}

/// True when a feature's dependency graph tab is open: there the list's layout key switches the
/// graph and its list, and clearing filters clears the graph's.
fn on_graph(store: Store) -> bool {
    on_feature_page(store)
        && store.graph.peek().tab == crate::logic::feature_graph::FeatureTab::Graph
}

const MAX_ROWS: usize = 50;

/// The keys a command lists, chords and two-key sequences alike.
fn chords(c: &crate::logic::keys::Command) -> Vec<&'static str> {
    c.keys.to_vec()
}

thread_local! {
    /// When the first key of a two-key sequence was pressed, and which key it was.
    static FIRST: std::cell::Cell<(f64, char)> = const { std::cell::Cell::new((f64::NEG_INFINITY, ' ')) };
}

/// Whether a dialog is over the page. Its own keys are its own, as on the TypeScript page.
fn dialog_open(store: Store) -> bool {
    *store.dialog.peek() != WriteDialog::None
        || *store.feature_dialog.peek() != app::FeatureDialog::None
        || store.leave.peek().is_some()
        || *store.sign_in_open.peek()
}

/// Marks a field as focused or not, so letter keys type while it is.
pub fn typing(mut store: Store, on: bool) {
    store.typing.set(on);
    if on {
        store.focus_rows.set(false);
    }
}

fn focus(id: &str) {
    // After the view a key opened has drawn.
    crate::dom::focus(id);
}

/// A key on the page. Letters do nothing while a field has the focus.
pub fn on_key(mut store: Store, e: KeyboardEvent) {
    let key = match e.key() {
        Key::Character(c) => c,
        k => k.to_string(),
    };
    let m = e.modifiers();
    if *store.overlay.peek() != Overlay::None {
        // The overlay handles its own keys; Escape closes it from anywhere.
        if key == "Escape" {
            e.prevent_default();
            store.overlay.set(Overlay::None);
        }
        return;
    }
    if dialog_open(store) {
        return;
    }
    let press = KeyPress {
        key,
        meta: m.meta(),
        ctrl: m.ctrl(),
        alt: m.alt(),
        in_text: *store.typing.peek(),
    };
    // G then F opens Features, as in Linear's two-key jumps. G still means Group by on its own;
    // the second key may land in the Group by field the first one focused.
    let plain = !press.meta && !press.ctrl && !press.alt;
    let mut one = press.key.chars();
    let letter = one.next().filter(|_| one.next().is_none());
    if plain && let Some(k) = letter {
        let now = net::now_ms();
        let (at, first) = FIRST.with(|f| f.get());
        let second = (now - at < SEQUENCE_MS)
            .then(|| sequence_command(&first.to_string(), &k.to_string()))
            .flatten();
        FIRST.with(|f| {
            f.set(if !press.in_text && starts_sequence(&k.to_string()) {
                (now, k)
            } else {
                (f64::NEG_INFINITY, ' ')
            })
        });
        if let Some(id) = second {
            e.prevent_default();
            run(store, id);
            return;
        }
    }
    let Some(id) = command_for(&press, net::on_mac()).filter(|id| HANDLED.contains(id)) else {
        return;
    };
    // Up and down move the list from the search field; Enter there is the field's own.
    if press.in_text && !matches!(id, "next" | "previous" | "close" | "palette") {
        return;
    }
    e.prevent_default();
    // Outside a list, G only starts G then F: there is no Group by field to go to.
    if id == "groupBy" && !matches!(*store.view.peek(), View::All | View::Blocked | View::Inbox) {
        return;
    }
    run(store, id);
}

/// Whether a doc editor is on the page: an artifact opened on the Artifacts tab, or the spec on
/// the Spec tab.
fn editor_open(store: Store) -> bool {
    store.editing.peek().is_some()
        || (on_feature_page(store)
            && store.graph.peek().tab == crate::logic::feature_graph::FeatureTab::Spec)
}

/// Carries out a command, from a key or the palette.
pub fn run(mut store: Store, id: &str) {
    let view = *store.view.peek();
    let in_list = matches!(view, View::All | View::Blocked | View::Inbox);
    if EDITOR.contains(&id) {
        // The editor's own keys reach it in its text box; the palette sends them here.
        if let Some(c) = EDITOR
            .iter()
            .find(|c| **c == id)
            .filter(|_| editor_open(store))
        {
            store.editor_command.set(Some(c));
        }
        return;
    }
    match id {
        "palette" => store.overlay.set(Overlay::Palette),
        "help" => store.overlay.set(Overlay::Help),
        "stopLine" => store.overlay.set(Overlay::StopLine),
        "theme" => {
            let t = *store.theme.peek();
            store.theme.set(t.other());
        }
        "accent" => {
            let a = store.accent.peek().other();
            net::local_set(app::ACCENT_KEY, a.key());
            store.accent.set(a);
        }
        "density" => {
            let compact = !*store.compact.peek();
            net::local_set(
                app::DENSITY_KEY,
                if compact { "compact" } else { "comfortable" },
            );
            store.compact.set(compact);
        }
        "goFeature" => {
            store.palette_query.set("Go to feature".into());
            store.overlay.set(Overlay::Palette);
        }
        "commitDecision" | "publishSpec" | "proposeDecision" if on_feature_page(store) => {
            store.feature_command.set(Some(match id {
                "commitDecision" => "commit",
                "publishSpec" => "publish",
                _ => "propose",
            }));
        }
        // On a feature's page the same key writes to its thread.
        "children" if on_feature_page(store) => store.feature_command.set(Some("comment")),
        // On Features the same keys walk its own rows, the thread or the graph.
        "next" | "previous" | "first" | "last" if view == View::Features => {
            let selector = if !on_feature_page(store) {
                ".feature-row"
            } else if on_graph(store) {
                ".gnode, .graph-row a"
            } else {
                ".thread-entry"
            };
            let (step, edge) = match id {
                "next" => (1, ""),
                "previous" => (-1, ""),
                edge => (0, edge),
            };
            crate::dom::focus_step(selector, step, edge);
        }
        "open" if in_list => {
            // Only a row the list shows; a selection the filters hid opens nothing.
            let id = store.selected.peek().clone();
            if let Some(id) = id.filter(|id| shown(store, id)) {
                app::open_item(store, Some(id));
            }
        }
        "close" => {
            if store.open.peek().is_some() {
                super::panel::close(store);
            } else if on_feature_page(store) && !editor_open(store) {
                // Back to the list of features. Not from a field: a half-written comment stays.
                if !*store.typing.peek() {
                    let left = store.feature.peek().clone();
                    app::open_feature(store, None);
                    if let Some(f) = left {
                        focus(&format!("feature-row-{f}"));
                    }
                }
            } else if !store.spec.peek().query.is_empty() {
                app::change_spec(store, |v| v.query.clear());
            } else if !store.marked.peek().is_empty() {
                app::mark_all(store, false);
            }
        }
        "view-home" => app::open_view(store, View::Home),
        "view-all" => app::open_view(store, View::All),
        "view-inbox" => app::open_view(store, View::Inbox),
        "view-blocked" => app::open_view(store, View::Blocked),
        "view-features" => app::open_view(store, View::Features),
        "view-map" => app::open_view(store, View::Map),
        "view-arch" => app::open_view(store, View::Arch),
        "metrics" => app::open_view(store, View::Metrics),
        "spend" => app::open_view(store, View::Spend),
        "prices" => app::open_view(store, View::Prices),
        "workers" => app::open_view(store, View::Workers),
        "sources" => app::open_view(store, View::Sources),
        "featureGraph" if on_feature_page(store) => {
            use crate::logic::feature_graph::{FeatureTab, GraphView};
            let v = store.graph.peek().clone();
            app::set_graph(
                store,
                if v.tab == FeatureTab::Graph {
                    GraphView::default()
                } else {
                    GraphView {
                        tab: FeatureTab::Graph,
                        ..v
                    }
                },
            );
        }
        // The editor says why the section is not there.
        "flowcharts" if on_feature_page(store) && editor_open(store) => {
            store.editor_command.set(Some("flowcharts"));
        }
        "linkProposals" | "flowcharts" if on_feature_page(store) => {
            use crate::logic::feature_graph::{FeatureTab, GraphView};
            if store.graph.peek().tab != FeatureTab::Artifacts {
                app::set_graph(
                    store,
                    GraphView {
                        tab: FeatureTab::Artifacts,
                        ..GraphView::default()
                    },
                );
            }
            // The section shows once the tracker's read is in: the keyboard lands on it then.
            let title = if id == "flowcharts" {
                "docs-flows-title"
            } else {
                "docs-links-title"
            };
            spawn(async move {
                crate::dom::focus_when_read(title).await;
            });
        }
        "layout" if on_graph(store) => {
            use crate::logic::feature_graph::GraphMode;
            let mut v = store.graph.peek().clone();
            v.mode = match v.mode {
                GraphMode::Graph => GraphMode::List,
                GraphMode::List => GraphMode::Graph,
            };
            app::set_graph(store, v);
        }
        "clearFilters" if on_graph(store) => {
            let v = store.graph.peek().unfiltered();
            app::set_graph(store, v);
        }
        "next" | "previous" | "first" | "last" | "left" | "right" if in_list => step(store, id),
        "search" | "filter" | "groupBy" | "layout" | "collapseGroups" | "expandGroups"
        | "clearFilters" | "saveView" | "children" => {
            if !in_list {
                app::open_view(store, View::All);
            }
            match id {
                "search" => focus("search"),
                "groupBy" => focus("group-by"),
                "filter" => {
                    crate::dom::open_filters();
                }
                "layout" if view != View::Inbox => app::change_spec(store, |v| {
                    v.layout = match v.layout {
                        Layout::List => Layout::Board,
                        Layout::Board => Layout::List,
                    }
                }),
                "collapseGroups" => work::collapse_all(store, true),
                "expandGroups" => work::collapse_all(store, false),
                "clearFilters" => app::change_spec(store, |v| v.filters.clear()),
                "saveView" => store.overlay.set(Overlay::SaveView(None)),
                "children" => work::toggle_child_cards(store),
                _ => {}
            }
        }
        "mark" if in_list => {
            let id = store.selected.peek().clone();
            if let Some(id) = id.filter(|id| shown(store, id)) {
                app::toggle_mark(store, &id);
            }
        }
        "markAll" if in_list => app::mark_all(store, true),
        "clearMarks" => app::mark_all(store, false),
        "undo" => app::undo_last(store),
        "signIn" => store.sign_in_open.set(true),
        // The writes act on the marked rows, else the open item or the selected row. Assign
        // and needs take one item.
        // A focused decision in the story belongs to the open item, whatever is marked.
        "redo" => {
            spawn(async move {
                let at = crate::dom::focused_decision_at().await;
                let open = store.open.peek().clone();
                let ids = match (at, open) {
                    (Some(_), Some(o)) => vec![o],
                    _ => app::targets(store),
                };
                if let [item] = ids.as_slice() {
                    app::open_dialog(
                        store,
                        WriteDialog::Redo {
                            item: item.clone(),
                            pick: at,
                        },
                    );
                }
            });
        }
        "accept" | "closeItems" | "flag" | "unflag" | "assign" | "needs" => {
            let ids = app::targets(store);
            if ids.is_empty() {
                return;
            }
            let one = (ids.len() == 1).then(|| ids[0].clone());
            match id {
                "accept" => app::confirm(store, ConfirmKind::Accept, &ids),
                "closeItems" => app::confirm(store, ConfirmKind::Close, &ids),
                "flag" | "unflag" => {
                    let kind = if id == "flag" {
                        WriteKind::Flag
                    } else {
                        WriteKind::Unflag
                    };
                    let now = *store.now.peek();
                    let take: Vec<String> = ids
                        .iter()
                        .filter(|i| app::item_now(store, i).is_some_and(|i| can(kind, &i, now)))
                        .cloned()
                        .collect();
                    if app::signed_in(store).is_none() {
                        store.sign_in_open.set(true);
                    } else if !take.is_empty() {
                        app::flag(store, &take, id == "flag");
                    }
                }
                "assign" => {
                    if let Some(item) = one {
                        app::assign(store, &item);
                    }
                }
                "needs" => {
                    if let Some(item) = one {
                        app::needs(store, &item);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Moves the selection: down and up the list, or across the board's columns and lanes.
fn step(mut store: Store, id: &str) {
    let next = {
        let snap = store.snap.peek();
        let Some(s) = snap.as_ref() else { return };
        let look = app::Look::peek(store);
        let spec = &look.spec;
        let shown = app::shown(s, &look);
        let current = store.selected.peek().clone();
        let cur = current.as_deref();
        let dir = match id {
            "next" => Direction::Down,
            "previous" => Direction::Up,
            "left" => Direction::Left,
            _ => Direction::Right,
        };
        let edge = if id == "first" {
            Edge::First
        } else {
            Edge::Last
        };
        let ends = matches!(id, "first" | "last");
        if spec.layout == Layout::Board && spec.view != View::Inbox {
            match swimlanes(&shown) {
                Some(lanes) if ends => lane_edge(&lanes, cur, edge),
                Some(lanes) => move_lanes(&lanes, cur, dir),
                None if ends => board_edge(&visible(&shown), cur, edge),
                None => move_board(&visible(&shown), cur, dir),
            }
        } else {
            let rows = shown_rows(&shown);
            match id {
                "next" => move_by(&rows, cur, 1),
                "previous" => move_by(&rows, cur, -1),
                "first" => rows.first().map(|r| r.id.clone()),
                "last" => rows.last().map(|r| r.id.clone()),
                _ => None,
            }
        }
    };
    if let Some(n) = next {
        store.focus_rows.set(true);
        store.selected.set(Some(n));
    }
}

/// Whether the list as it stands shows the row `id`.
fn shown(store: Store, id: &str) -> bool {
    let snap = store.snap.peek();
    let Some(s) = snap.as_ref() else { return false };
    let look = app::Look::peek(store);
    let shown = app::shown(s, &look);
    shown_rows(&shown).iter().any(|r| r.id == id)
}

/// Shows an item the palette picked: in the list as it stands when it is there, else in plain
/// All work, opening the group or root it sits in.
fn show_item(mut store: Store, id: &str) {
    let in_list = matches!(*store.view.peek(), View::All | View::Blocked | View::Inbox);
    let here = in_list && {
        let snap = store.snap.peek();
        snap.as_ref().is_some_and(|s| {
            let look = app::Look::peek(store);
            in_scope(&app::shown(s, &look)).iter().any(|i| i.id == id)
        })
    };
    if !here {
        app::show_spec(
            store,
            ViewSpec {
                view: View::All,
                ..ViewSpec::default()
            },
            true,
        );
    }
    let pick = {
        let snap = store.snap.peek();
        let Some(s) = snap.as_ref() else { return };
        let look = app::Look::peek(store);
        selection_for(&app::shown(s, &look), id)
    };
    // A root picked for its sub-task opens its list, and a folded group opens.
    if pick != id {
        let mut e = store.expanded.peek().clone();
        if !e.contains(&pick) {
            e.push(pick.clone());
            store.expanded.set(e);
        }
    }
    store.focus_rows.set(true);
    store.selected.set(Some(pick));
}

/// Whether the palette lists a command now: a write the log or the sign-in cannot take is left
/// out, as the TypeScript page did.
fn offered(store: Store, id: &str) -> bool {
    let snap = store.snap.peek();
    let items = snap.as_ref().map(|s| s.items.as_slice()).unwrap_or(&[]);
    let signed_in = app::signed_in(store).is_some();
    match id {
        "flag" | "unflag" => log_takes(items, FLAG_FORMAT),
        "assign" => signed_in && log_takes(items, ASSIGN_FORMAT),
        "needs" => signed_in && log_takes(items, NEEDS_FORMAT),
        "redo" => signed_in,
        "stopLine" => {
            signed_in
                && log_takes(items, LINE_FORMAT)
                && snap
                    .as_ref()
                    .is_some_and(|s| !stoppable_repos(&s.items, &s.mains, &s.lines).is_empty())
        }
        "goFeature" => snap.as_ref().is_some_and(|s| !s.features.is_empty()),
        // Linking is the Artifacts tab's; the spec on the Spec tab is linked already.
        "docLink" => store.editing.peek().is_some(),
        _ => true,
    }
}

fn entries(store: Store) -> Vec<Entry> {
    let mut out: Vec<Entry> = COMMANDS
        .iter()
        .filter(|c| c.id != "palette" && HANDLED.contains(&c.id))
        .filter(|c| !FEATURE_PAGE.contains(&c.id) || on_feature_page(store))
        .filter(|c| !EDITOR.contains(&c.id) || editor_open(store))
        .filter(|c| offered(store, c.id))
        .map(|c| Entry {
            key: format!("cmd:{}", c.id),
            label: c.label.to_string(),
            hint: None,
            section: "Commands",
        })
        .collect();
    let snap = store.snap.peek();
    let spec = store.spec.peek();
    if let Some(s) = snap.as_ref() {
        let look = app::Look::peek(store);
        let scoped = in_scope(&app::shown(s, &look));
        for f in facets(&scoped, &spec.filters) {
            for (v, n) in &f.values {
                let name = facet_value_label(f.facet, v);
                let label = f.facet.label().to_lowercase();
                out.push(Entry {
                    key: format!("filter:{}:{v}", f.facet.key()),
                    label: if spec.filters.get(&f.facet) == Some(v) {
                        format!("Remove filter {label} {name}")
                    } else {
                        format!("Filter by {label}: {name}")
                    },
                    hint: Some(crate::logic::plural(*n, "item", "items")),
                    section: "Commands",
                });
            }
        }
    }
    let by = effective_group(spec.view, spec.group.as_deref());
    for (id, label) in
        std::iter::once((NO_GROUP, "None")).chain(GROUP_KEYS.iter().map(|k| (k.id, k.label)))
    {
        if id != by {
            out.push(Entry {
                key: format!("group:{id}"),
                label: format!("Group by: {label}"),
                hint: None,
                section: "Commands",
            });
        }
    }
    if let Some(s) = snap.as_ref() {
        for f in sort_rows(&s.features) {
            out.push(Entry {
                key: format!("feature:{}", f.id),
                label: format!("Go to feature: {}", f.name()),
                hint: Some(format!("{} · {}", light_word(&f.light.light), f.id)),
                section: "Commands",
            });
        }
    }
    for v in store.saved.peek().iter() {
        out.push(Entry {
            key: format!("view:{}", v.search),
            label: format!("Open view: {}", v.name),
            hint: None,
            section: "Commands",
        });
    }
    if let Some(s) = snap.as_ref() {
        for i in &s.items {
            out.push(Entry {
                key: format!("item:{}", i.id),
                label: i.title.clone(),
                hint: Some(format!("{} · {}", i.id, stage_label(&i.stage))),
                section: "Items",
            });
        }
    }
    out
}

fn choose(mut store: Store, e: &Entry) {
    store.overlay.set(Overlay::None);
    let (kind, rest) = e.key.split_once(':').unwrap_or(("", ""));
    match kind {
        "cmd" => run(store, rest),
        "view" => app::open_search(store, rest),
        "group" => {
            let g = rest.to_string();
            if !matches!(*store.view.peek(), View::All | View::Blocked) {
                app::open_view(store, View::All);
            }
            app::change_spec(store, |v| v.group = Some(g));
            app::settle(store);
        }
        "filter" => {
            let Some((facet, value)) = rest.split_once(':') else {
                return;
            };
            let Some(facet) = Facet::ALL.into_iter().find(|f| f.key() == facet) else {
                return;
            };
            let value = value.to_string();
            app::change_spec(store, |v| {
                let on = v.filters.get(&facet) == Some(&value);
                v.filters = set_filter(&v.filters, facet, (!on).then_some(value.as_str()));
            });
        }
        "item" => show_item(store, rest),
        "feature" => app::open_feature(store, Some(rest.to_string())),
        _ => {}
    }
}

/// Whatever sits over the page.
#[component]
pub fn Overlays() -> Element {
    let store: Store = use_context();
    match store.overlay.read().clone() {
        Overlay::None => rsx! {},
        Overlay::Palette => rsx! { Palette {} },
        Overlay::Help => rsx! { Help {} },
        Overlay::SaveView(editing) => rsx! { SaveView { editing } },
        Overlay::QueueTriage => rsx! { super::triage::QueueTriage {} },
        Overlay::StopLine => rsx! { StopLine {} },
    }
}

#[component]
fn Palette() -> Element {
    let mut store: Store = use_context();
    // "Go to feature" opens it with that typed in; the next open starts empty.
    let mut query = use_signal(move || {
        let q = store.palette_query.peek().clone();
        if !q.is_empty() {
            store.palette_query.set(String::new());
        }
        q
    });
    let mut active = use_signal(|| 0usize);
    let all = use_hook(|| entries(store));
    let shown: Vec<Entry> = rank(&all, &query.read())
        .into_iter()
        .take(MAX_ROWS)
        .collect();
    let at = (*active.read()).min(shown.len().saturating_sub(1));
    let mac = net::on_mac();
    let for_keys = shown.clone();
    rsx! {
        div { class: "scrim", onclick: move |_| store.overlay.set(Overlay::None) }
        div {
            class: "dialog surface palette",
            role: "dialog",
            "aria-modal": "true",
            aria_label: "Command palette",
            input {
                class: "palette-input",
                r#type: "text",
                role: "combobox",
                "aria-expanded": "true",
                "aria-controls": "palette-list",
                "aria-autocomplete": "list",
                "aria-activedescendant": if shown.is_empty() { None } else { Some(format!("pal-{at}")) },
                aria_label: "Type a command or search items",
                placeholder: "Type a command or search items",
                autocomplete: "off",
                spellcheck: "false",
                autofocus: true,
                onmounted: move |e| async move {
                    let _ = e.data().set_focus(true).await;
                },
                oninput: move |e| {
                    query.set(e.value());
                    active.set(0);
                },
                onkeydown: move |e: KeyboardEvent| {
                    let n = for_keys.len();
                    match e.key() {
                        Key::ArrowDown | Key::ArrowUp if n > 0 => {
                            e.prevent_default();
                            let down = e.key() == Key::ArrowDown;
                            active.set((at + if down { 1 } else { n - 1 }) % n);
                        }
                        Key::Enter => {
                            e.prevent_default();
                            if let Some(entry) = for_keys.get(at) {
                                choose(store, entry);
                            }
                        }
                        _ => {}
                    }
                },
            }
            ul { id: "palette-list", role: "listbox", aria_label: "Results",
                for (i , e) in shown.iter().enumerate() {
                    PaletteRow {
                        key: "{e.key}",
                        index: i,
                        entry: e.clone(),
                        selected: i == at,
                        first_of_section: i == 0 || shown[i - 1].section != e.section,
                        chord: e.key.strip_prefix("cmd:").and_then(command).and_then(|c| chords(c).first().copied()).map(|k| display_chord(k, mac)),
                        on_hover: move |i| active.set(i),
                    }
                }
            }
            p { class: "note palette-none", role: "status",
                if shown.is_empty() {
                    "No command or item matches “{query}”."
                }
            }
        }
    }
}

#[component]
fn PaletteRow(
    index: usize,
    entry: Entry,
    selected: bool,
    first_of_section: bool,
    chord: Option<Vec<String>>,
    on_hover: EventHandler<usize>,
) -> Element {
    let store: Store = use_context();
    let e = entry.clone();
    let kind = if entry.section == "Items" {
        "Item"
    } else {
        "Command"
    };
    rsx! {
        li {
            id: "pal-{index}",
            role: "option",
            class: "palette-row",
            "aria-selected": "{selected}",
            onclick: move |_| choose(store, &e),
            onmousemove: move |_| {
                if !selected {
                    on_hover.call(index);
                }
            },
            span { class: "palette-section", aria_hidden: if first_of_section { None } else { Some("true") },
                if first_of_section { "{kind}" }
            }
            span { class: "palette-label", "{entry.label}" }
            if let Some(h) = &entry.hint {
                span { class: "palette-hint", "{h}" }
            }
            if let Some(keys) = chord {
                Chord { keys }
            }
        }
    }
}

#[component]
fn Chord(keys: Vec<String>) -> Element {
    rsx! {
        span { class: "chord",
            for k in keys {
                if k == "then" {
                    span { class: "chord-then", " then " }
                } else {
                    kbd { "{k}" }
                }
            }
        }
    }
}

/// Every key the page answers, by group.
#[component]
fn Help() -> Element {
    let mut store: Store = use_context();
    let mac = net::on_mac();
    let mut groups: Vec<&str> = Vec::new();
    for c in COMMANDS
        .iter()
        .filter(|c| HANDLED.contains(&c.id) && !chords(c).is_empty())
    {
        if !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    rsx! {
        div { class: "scrim", onclick: move |_| store.overlay.set(Overlay::None) }
        div {
            class: "dialog surface help",
            id: "help",
            tabindex: "-1",
            role: "dialog",
            // The dialog takes the focus at its top, so Tab reaches Close and the page stays put.
            onmounted: move |_| {
                crate::dom::focus_still("help");
            },
            "aria-modal": "true",
            "aria-labelledby": "help-title",
            h2 { id: "help-title", class: "title", "Keyboard shortcuts" }
            for g in groups {
                h3 { class: "help-group", "{g}" }
                dl { class: "help-list",
                    for c in COMMANDS.iter().filter(|c| c.group == g && HANDLED.contains(&c.id) && !chords(c).is_empty()) {
                        div { class: "help-row",
                            dt {
                                for (n , k) in chords(c).into_iter().enumerate() {
                                    if n > 0 {
                                        span { class: "or", "or" }
                                    }
                                    Chord { keys: display_chord(k, mac) }
                                }
                            }
                            dd { "{c.label}" }
                        }
                    }
                }
            }
            p { class: "note", "Letter keys do nothing while you type in a field; Esc leaves it." }
            div { class: "btns end",
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| store.overlay.set(Overlay::None),
                    "Close"
                }
            }
        }
    }
}

/// A starting name for Save view: the view, filters, search and layout in words.
fn suggest(spec: &ViewSpec) -> String {
    let view = match spec.view {
        View::Blocked => "Blocked",
        View::Inbox => "Needs you",
        View::Home => "Home",
        _ => "",
    };
    let group = spec
        .group
        .as_deref()
        .filter(|g| *g != effective_group(spec.view, None) && *g != NO_GROUP)
        .map(|g| format!("by {}", group_label(g).to_lowercase()));
    [
        view.to_string(),
        summary(&spec.filters),
        if spec.query.trim().is_empty() {
            String::new()
        } else {
            format!("“{}”", spec.query.trim())
        },
        group.unwrap_or_default(),
        if spec.layout == Layout::Board {
            "board".into()
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ")
}

/// Names the current list as a saved view, or renames or deletes one.
#[component]
fn SaveView(editing: Option<String>) -> Element {
    let mut store: Store = use_context();
    let start = editing
        .clone()
        .unwrap_or_else(|| suggest(&store.spec.peek()));
    let mut name = use_signal(|| start);
    let mut problem = use_signal(|| None::<String>);
    let title = editing
        .as_ref()
        .map_or_else(|| "Save this view".to_string(), |n| format!("Edit “{n}”"));
    let ed = editing.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let list = store.saved.peek().clone();
        let n = name.peek().clone();
        let result = match &ed {
            None => save_view(&list, &n, &store.spec.peek()),
            Some(from) => rename_view(&list, from, &n),
        };
        match result {
            Ok(next) => {
                app::keep_saved(store, next);
                store.overlay.set(Overlay::None);
            }
            Err(p) => problem.set(Some(p)),
        }
    };
    let del = editing.clone();
    let invalid = problem.read().is_some();
    rsx! {
        div { class: "scrim", onclick: move |_| store.overlay.set(Overlay::None) }
        div {
            class: "dialog surface",
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "view-dialog-title",
            h2 { id: "view-dialog-title", class: "title", "{title}" }
            form { onsubmit: submit,
                div { class: "field",
                    label { r#for: "view-name", class: "field-label", "Name" }
                    input {
                        id: "view-name",
                        r#type: "text",
                        autocomplete: "off",
                        required: true,
                        "aria-describedby": "view-name-error",
                        "aria-invalid": if invalid { Some("true") } else { None },
                        value: "{name}",
                        onmounted: move |e| async move {
                            let _ = e.data().set_focus(true).await;
                            crate::dom::select_text("view-name");
                        },
                        oninput: move |e| {
                            let v = e.value();
                            // Say a clash as it is typed, so the save does not fail by surprise.
                            let list = store.saved.peek().clone();
                            problem.set(name_problem(&list, &v, None).filter(|_| !v.trim().is_empty()).filter(|_| {
                                editing.as_deref().is_none_or(|from| from.to_lowercase() != v.trim().to_lowercase())
                            }));
                            name.set(v);
                        },
                    }
                    p { id: "view-name-error", class: "field-error", role: "alert",
                        if let Some(p) = problem.read().as_ref() {
                            "{p}"
                        }
                    }
                }
                div { class: "btns end",
                    if let Some(n) = del {
                        button {
                            class: "btn danger",
                            r#type: "button",
                            onclick: move |_| {
                                let next = delete_view(&store.saved.peek(), &n);
                                app::keep_saved(store, next);
                                store.overlay.set(Overlay::None);
                            },
                            "Delete view"
                        }
                        span { class: "spacer" }
                    }
                    button { class: "btn ghost", r#type: "button", onclick: move |_| store.overlay.set(Overlay::None), "Cancel" }
                    button { class: "btn primary", r#type: "submit", "Save" }
                }
            }
        }
    }
}

/// Stops a repo's line: which repo, and why.
#[component]
fn StopLine() -> Element {
    let mut store: Store = use_context();
    let repos = use_hook(|| {
        store
            .snap
            .peek()
            .as_ref()
            .map_or_else(Vec::new, |s| stoppable_repos(&s.items, &s.mains, &s.lines))
    });
    let mut picked = use_signal(|| 0usize);
    let mut reason = use_signal(String::new);
    let mut sending = use_signal(|| false);
    let mut problem = use_signal(|| None::<String>);
    let choices = repos.clone();
    let submit = move |e: FormEvent| {
        e.prevent_default();
        let Some(repo) = choices.get(*picked.peek()) else {
            return;
        };
        let r = match stop_request(repo, &reason.peek()) {
            Ok(r) => r,
            Err(why) => {
                problem.set(Some(why.into()));
                return;
            }
        };
        sending.set(true);
        problem.set(None);
        spawn(async move {
            match app::feature_send(store, r).await {
                Ok(_) => store.overlay.set(Overlay::None),
                Err((why, _)) => {
                    problem.set(Some(why));
                    sending.set(false);
                }
            }
        });
    };
    let invalid = problem.read().is_some();
    let busy = *sending.read();
    rsx! {
        div { class: "scrim", onclick: move |_| store.overlay.set(Overlay::None) }
        div {
            class: "dialog surface",
            role: "dialog",
            "aria-modal": "true",
            "aria-labelledby": "stop-line-title",
            h2 { id: "stop-line-title", class: "title", "Stop a repo's line" }
            p { class: "note",
                "New work that would push to the repo waits until someone restarts it. Work already held carries on."
            }
            form { onsubmit: submit,
                div { class: "field",
                    label { r#for: "stop-line-repo", class: "field-label", "Repository" }
                    select {
                        id: "stop-line-repo",
                        class: "field-select",
                        onchange: move |e| picked.set(e.value().parse().unwrap_or(0)),
                        for (n , r) in repos.iter().enumerate() {
                            option { key: "{n}", value: "{n}", selected: *picked.read() == n, "{r.repo} ({r.source})" }
                        }
                    }
                }
                div { class: "field",
                    label { r#for: "stop-line-reason", class: "field-label", "Why" }
                    input {
                        id: "stop-line-reason",
                        r#type: "text",
                        autocomplete: "off",
                        required: true,
                        maxlength: "{MAX_LINE_REASON}",
                        "aria-describedby": "stop-line-error",
                        "aria-invalid": if invalid { Some("true") } else { None },
                        value: "{reason}",
                        onmounted: move |e| async move {
                            let _ = e.data().set_focus(true).await;
                        },
                        oninput: move |e| reason.set(e.value()),
                    }
                    p { id: "stop-line-error", class: "field-error", role: "alert",
                        if let Some(p) = problem.read().as_ref() {
                            "{p}"
                        }
                    }
                }
                div { class: "btns end",
                    button { class: "btn ghost", r#type: "button", onclick: move |_| store.overlay.set(Overlay::None), "Cancel" }
                    button { class: "btn primary", r#type: "submit", disabled: busy,
                        if busy { "Stopping" } else { "Stop the line" }
                    }
                }
            }
        }
    }
}

/// The sidebar's saved views: each opens its list, with Edit beside it.
#[component]
pub fn SavedNav() -> Element {
    let mut store: Store = use_context();
    let saved = store.saved.read().clone();
    let spec = store.spec.read().clone();
    rsx! {
        div { class: "nav-sec", "Saved views" }
        if saved.is_empty() {
            p { class: "nav-note", "Filter or search, then Save view." }
        }
        for v in saved {
            div { class: "saved-row", key: "{v.name}",
                a {
                    href: "?{v.search}",
                    "aria-current": if crate::logic::views::same_view(&spec, &decode_spec(&v.search)) { Some("page") } else { None },
                    onclick: {
                        let search = v.search.clone();
                        move |e: MouseEvent| {
                            let m = e.modifiers();
                            if m.ctrl() || m.meta() || m.shift() {
                                return;
                            }
                            e.prevent_default();
                            app::open_search(store, &search);
                        }
                    },
                    span { "{v.name}" }
                }
                button {
                    class: "btn ghost small",
                    r#type: "button",
                    aria_label: "Edit {v.name}",
                    onclick: {
                        let n = v.name.clone();
                        move |_| store.overlay.set(Overlay::SaveView(Some(n.clone())))
                    },
                    "Edit"
                }
            }
        }
    }
}
