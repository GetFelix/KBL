//! The Sources page, under Settings: the repositories and projects the team's ingest workers
//! read, the connections they read them through, and the rule templates they share. A page of
//! its own rather than the TypeScript dashboard's "Settings: Sources" dialog. Each list is the
//! tracker's answer under the viewer's team; how each source is doing comes from the work log
//! (its open items and arrivals) and the stalled repositories it records.

use std::collections::{BTreeMap, BTreeSet};

use dioxus::dioxus_core::{Runtime, current_scope_id};
use dioxus::prelude::*;

use super::Top;
use super::palette::typing;
use crate::app::{self, Store};
use crate::logic::activity::since;
use crate::logic::first_import::{Reading, sync_of, why_text, zero_reason};
use crate::logic::signin::encode_component;
use crate::logic::sources::{
    Access, Blocked, Bulk, Check, CheckReport, Connection, Level, Paste, RuleChoice, SourceDetail,
    SourceRow, State, Status, Template, Vendor, Verdict, Workers, access_message, blocked_of,
    bulk_confirm, bulk_result, filter_sources, issue_link, key_line_fingerprint, key_line_problem,
    key_problem, parse_connections, parse_detail, parse_opens, parse_sources, parse_templates,
    parse_workers, paste_problem, preview_verdict, refusal_message, report_summary, rules_text,
    sealed_body, secret_problem, status_of, with_workers, workers_text,
};
use crate::tracker::Outcome;

mod edit;
use edit::{AddSources, RulesPane, TemplatePane};

/// The confirm shows this many sources and counts the rest.
const CONFIRM_SHOWN: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Sources,
    Connections,
    Templates,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Sources, Tab::Connections, Tab::Templates];

    fn label(self) -> &'static str {
        match self {
            Tab::Sources => "Sources",
            Tab::Connections => "Connections",
            Tab::Templates => "Templates",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Tab::Sources => "sources",
            Tab::Connections => "connections",
            Tab::Templates => "templates",
        }
    }
}

/// What the tracker last listed for the team.
#[derive(Clone, Default, PartialEq)]
struct Lists {
    loaded: bool,
    rows: Vec<SourceRow>,
    next: Option<String>,
    connections: Vec<Connection>,
    /// How each connection's workers stand, by connection name.
    workers: BTreeMap<String, Workers>,
    templates: Vec<Template>,
    /// Why the sources could not be listed.
    error: Option<String>,
}

/// A dry run of the open source.
#[derive(Clone, PartialEq)]
enum Dry {
    Idle,
    Asking,
    Done(Check),
    Failed(String),
}

/// The page's state, shared by its parts.
#[derive(Clone, Copy, PartialEq)]
struct Page {
    /// The page's own scope. Its work runs there, so a part that closes while it waits (the
    /// bulk confirm, the detail) does not take the work with it.
    scope: ScopeId,
    lists: Signal<Lists>,
    selected: Signal<BTreeSet<String>>,
    detail: Signal<Option<SourceDetail>>,
    dry: Signal<Dry>,
    /// Bumped each time the open source changes, so a dry run that ends late is dropped.
    opened: Signal<u32>,
    confirm: Signal<Option<(Bulk, Vec<String>)>>,
    status: Signal<String>,
    busy: Signal<bool>,
    tab: Signal<Tab>,
    /// The open source's rules are being edited.
    editing: Signal<bool>,
    /// Add sources is open above the table.
    adding: Signal<bool>,
}

impl Page {
    fn spawn(self, work: impl Future<Output = ()> + 'static) {
        Runtime::current().in_scope(self.scope, || {
            spawn(work);
        });
    }

    /// Lists the sources, connections and templates again. `more` adds the next page of sources.
    fn load(mut self, store: Store, more: bool) {
        let after = if more {
            self.lists.peek().next.clone()
        } else {
            None
        };
        self.spawn(async move {
            let path = match &after {
                Some(a) => format!("sources?limit=50&after={}", encode_component(a)),
                None => "sources?limit=50".to_string(),
            };
            let (o, b) = app::sources_call(store, "GET", path, None).await;
            let mut l = self.lists.peek().clone();
            l.loaded = true;
            if matches!(o, Outcome::Ok { .. }) {
                let page = parse_sources(&b);
                if after.is_some() {
                    l.rows.extend(page.rows);
                } else {
                    l.rows = page.rows;
                }
                l.next = page.next;
                l.workers.extend(parse_workers(&b));
                l.error = None;
            } else {
                l.error = Some(refusal_message(&o));
            }
            if !more {
                let (c, cb) =
                    app::sources_call(store, "GET", "connections?limit=200".into(), None).await;
                if matches!(c, Outcome::Ok { .. }) {
                    l.connections = parse_connections(&cb).rows;
                    for c in &l.connections {
                        if let Some(w) = &c.workers {
                            l.workers.insert(c.name.clone(), w.clone());
                        }
                    }
                }
                let (t, tb) =
                    app::sources_call(store, "GET", "rule-templates?limit=200".into(), None).await;
                if matches!(t, Outcome::Ok { .. }) {
                    l.templates = parse_templates(&tb).rows;
                }
            }
            // A source that is gone leaves the selection.
            let ids: BTreeSet<String> = l.rows.iter().map(|r| r.source.clone()).collect();
            self.selected.write().retain(|s| ids.contains(s));
            self.lists.set(l);
        });
    }

    /// Opens a source's detail, read fresh from the tracker.
    fn open(mut self, store: Store, source: String) {
        *self.opened.write() += 1;
        self.dry.set(Dry::Idle);
        self.editing.set(false);
        self.spawn(async move {
            let (o, b) = app::sources_call(
                store,
                "GET",
                format!("sources/{}", encode_component(&source)),
                None,
            )
            .await;
            match parse_detail(&b).filter(|_| matches!(o, Outcome::Ok { .. })) {
                Some(d) => self.detail.set(Some(d)),
                None => {
                    self.detail.set(None);
                    self.status.set(if matches!(o, Outcome::Ok { .. }) {
                        format!("The tracker sent no detail for {source}.")
                    } else {
                        refusal_message(&o)
                    });
                }
            }
        });
    }

    fn close(mut self) {
        *self.opened.write() += 1;
        self.detail.set(None);
        self.dry.set(Dry::Idle);
        self.editing.set(false);
    }

    /// Turns the open source's rules editor on or off. A dry run of the other side is dropped:
    /// it read other rules.
    fn edit(mut self, on: bool) {
        *self.opened.write() += 1;
        self.dry.set(Dry::Idle);
        self.editing.set(on);
    }

    /// A dry run of the open source: of its saved rules, or of `draft` when it is given.
    fn dry_run(mut self, store: Store, source: String, draft: Option<RuleChoice>) {
        let at = *self.opened.peek();
        self.dry.set(Dry::Asking);
        let opened = self.opened;
        self.spawn(async move {
            let alive = move || *opened.peek() == at;
            let Some(r) = app::dry_run(store, source, draft, alive).await else {
                return;
            };
            if *opened.peek() == at {
                self.dry.set(match r {
                    Ok(c) => Dry::Done(c),
                    Err(why) => Dry::Failed(why),
                });
            }
        });
    }

    fn run_bulk(mut self, store: Store, verb: Bulk, sources: Vec<String>) {
        if *self.busy.peek() {
            return;
        }
        self.busy.set(true);
        self.confirm.set(None);
        self.status.set(format!("{}...", verb.verb()));
        let open = self.detail.peek().as_ref().map(|d| d.row.source.clone());
        self.spawn(async move {
            let (done, why) = app::bulk_sources(store, verb, sources.clone()).await;
            self.busy.set(false);
            self.status.set(bulk_result(verb, done, why.as_deref()));
            if verb == Bulk::Remove {
                self.selected.write().retain(|s| !sources.contains(s));
            }
            match open {
                Some(s) if verb == Bulk::Remove && sources.contains(&s) => self.close(),
                Some(s) if sources.contains(&s) => self.open(store, s),
                _ => {}
            }
            self.load(store, false);
        });
    }
}

#[component]
pub fn Sources() -> Element {
    let mut store: Store = use_context();
    let page = Page {
        scope: current_scope_id(),
        lists: use_signal(Lists::default),
        selected: use_signal(BTreeSet::new),
        detail: use_signal(|| None),
        dry: use_signal(|| Dry::Idle),
        opened: use_signal(|| 0),
        confirm: use_signal(|| None),
        status: use_signal(String::new),
        busy: use_signal(|| false),
        tab: use_signal(|| {
            fixture("tab")
                .and_then(|k| Tab::ALL.into_iter().find(|t| t.key() == k))
                .unwrap_or(Tab::Sources)
        }),
        editing: use_signal(|| false),
        adding: use_signal(|| fixture("add").is_some()),
    };
    let mut tab = page.tab;
    let mut shown_once = use_signal(|| false);
    // The built-in log's `source=ID` opens that source, `edit=1` its rules editor, `dry=1` runs
    // its dry run and `confirm=VERB` asks that bulk action for every source, for screenshots.
    use_effect(move || {
        if !page.lists.read().loaded || *shown_once.peek() {
            return;
        }
        shown_once.set(true);
        let mut page = page;
        if let Some(s) = fixture("source") {
            let s = s.replace("%3A", ":").replace("%2F", "/");
            page.open(store, s.clone());
            let edit = fixture("edit").is_some();
            let dry = fixture("dry").is_some();
            if edit || dry {
                spawn(async move {
                    crate::net::sleep(200).await;
                    if edit {
                        page.edit(true);
                    }
                    if dry {
                        crate::net::sleep(100).await;
                        page.dry_run(store, s, None);
                    }
                });
            }
        }
        if let Some(v) = fixture("confirm") {
            let verb = [Bulk::Pause, Bulk::Resume, Bulk::Remove]
                .into_iter()
                .find(|b| b.key() == v);
            let all: Vec<String> = page
                .lists
                .peek()
                .rows
                .iter()
                .map(|r| r.source.clone())
                .collect();
            if let Some(verb) = verb {
                page.selected.set(all.iter().cloned().collect());
                page.confirm.set(Some((verb, all)));
            }
        }
    });
    let access = app::sources_access(store);
    let ready = access == Access::Ready;
    // Lists again on each sign-in: another person may see another team.
    use_effect(move || {
        let signed = store.tracker.read().is_some();
        let _ = store.teams.read();
        if signed {
            page.load(store, false);
        }
    });
    let top = rsx! {
        Top {
            title: "Sources".to_string(),
            sub: "The repositories and projects the team's ingest workers read, the connections they read them through, and the rule templates they share.".to_string(),
        }
    };
    if !ready {
        return rsx! {
            {top}
            section { class: "surface later", "data-access": "",
                p { class: "title", "Sources need a sign-in" }
                p { class: "note", "{access_message(&access)}" }
                if access == Access::SignedOut {
                    button { class: "btn small", r#type: "button", onclick: move |_| store.sign_in_open.set(true), "Sign in" }
                }
            }
        };
    }
    let now = *store.now.read();
    let t = *tab.read();
    let status = page.status.read().clone();
    rsx! {
        {top}
        div { class: "chips src-tabs", role: "tablist", aria_label: "Sources settings",
            for x in Tab::ALL {
                button {
                    key: "{x.key()}",
                    class: "chip",
                    r#type: "button",
                    role: "tab",
                    id: "src-tab-{x.key()}",
                    "data-on": if x == t { Some("") } else { None },
                    aria_selected: if x == t { "true" } else { "false" },
                    aria_controls: "src-panel",
                    onclick: move |_| tab.set(x),
                    "{x.label()}"
                }
            }
        }
        div { id: "src-panel", role: "tabpanel", aria_labelledby: "src-tab-{t.key()}",
            match t {
                Tab::Sources => rsx! { SourcesTab { page, now } },
                Tab::Connections => rsx! { ConnectionsTab { page } },
                Tab::Templates => rsx! { TemplatesTab { page } },
            }
        }
        p { class: "note src-status", role: "status", "data-src-status": "", "{status}" }
    }
}

/// One parameter of the built-in log's link; none in other builds.
fn fixture(k: &str) -> Option<String> {
    #[cfg(feature = "fixture")]
    return app::fixture_param(k);
    #[cfg(not(feature = "fixture"))]
    {
        let _ = k;
        None
    }
}

/// How each listed source is doing, from the work log and its connection's workers.
fn statuses(
    store: Store,
    rows: &[SourceRow],
    workers: &BTreeMap<String, Workers>,
) -> Vec<(SourceRow, Status)> {
    let snap = store.snap.read();
    let (places, stalled) = snap
        .as_ref()
        .map(|s| (&s.places[..], &s.sources.stalled[..]))
        .unwrap_or((&[], &[]));
    rows.iter()
        .map(|r| {
            let s = status_of(r, places, stalled);
            (r.clone(), with_workers(s, r, workers.get(&r.connection)))
        })
        .collect()
}

/// The connections nothing polls, each with why and its group, for the note over the table.
fn unpolled(lists: &Lists) -> Vec<(String, String, Blocked)> {
    lists
        .connections
        .iter()
        .filter(|c| c.active_sources > 0)
        .filter_map(|c| {
            let b = blocked_of(lists.workers.get(&c.name))?;
            Some((c.name.clone(), c.group.clone(), b))
        })
        .collect()
}

/// Says plainly which connections nothing reads, why, and what to do, over the sources table.
#[component]
fn Unpolled(page: Page) -> Element {
    let lists = page.lists.read().clone();
    let mut tab = page.tab;
    let rows = unpolled(&lists);
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        section { class: "surface span-12 src-unpolled", role: "alert", "data-unpolled": "",
            p { class: "title", "Nothing is reading these sources" }
            for (name, group, b) in rows {
                div { key: "{name}", class: "src-unpolled-row", "data-blocked": "{name}",
                    p { "{b.text()} ({name})." }
                    p { class: "note", "{b.fix(&group)}" }
                }
            }
            div { class: "btns",
                button { class: "btn small", r#type: "button", onclick: move |_| tab.set(Tab::Connections), "Open Connections" }
            }
        }
    }
}

/// What the page knows of one source's reading: from its row, the worker's stall for its
/// repository, and the gateway's sync for its vendor (never per repository).
fn reading_of(store: Store, r: &SourceRow, s: &Status) -> Reading {
    let snap = store.snap.read();
    Reading {
        paused: r.paused,
        failing: s.failing,
        sync: snap
            .as_ref()
            .and_then(|x| sync_of(r.vendor.key(), &x.sources.sources)),
        open: s.open,
        last_import_ms: s.last_ms,
        changed_ms: r.changed_ms,
    }
}

/// When the vendor's worker last read, from the gateway's sync: None while it reports none.
fn last_read(store: Store, r: &SourceRow) -> Option<f64> {
    store
        .snap
        .read()
        .as_ref()
        .and_then(|x| sync_of(r.vendor.key(), &x.sources.sources))
        .and_then(|k| k.last_ms)
}

fn ago(ms: f64, now: f64) -> String {
    if ms > 0.0 {
        since(ms, now)
    } else {
        "none yet".into()
    }
}

#[component]
fn SourcesTab(page: Page, now: f64) -> Element {
    let store: Store = use_context();
    let mut query = use_signal(String::new);
    let mut state = use_signal(|| None::<State>);
    let mut selected = page.selected;
    let mut confirm = page.confirm;
    let lists = page.lists.read().clone();
    let all = statuses(store, &lists.rows, &lists.workers);
    let status = |r: &SourceRow| {
        all.iter()
            .find(|(x, _)| x.source == r.source)
            .map(|x| x.1)
            .unwrap_or_else(|| status_of(r, &[], &[]))
    };
    let shown: Vec<SourceRow> = filter_sources(&lists.rows, &query.read(), *state.read(), status)
        .into_iter()
        .cloned()
        .collect();
    let picked: Vec<String> = shown
        .iter()
        .filter(|r| selected.read().contains(&r.source))
        .map(|r| r.source.clone())
        .collect();
    let every = !shown.is_empty() && picked.len() == shown.len();
    let (mut open, mut arrived, mut failing, mut paused) = (0, 0, 0, 0);
    for (_, s) in &all {
        open += s.open;
        arrived += s.arrived;
        failing += usize::from(s.state == State::Failing);
        paused += usize::from(s.state == State::Paused);
    }
    let more = if lists.next.is_some() { "+" } else { "" };
    let busy = *page.busy.read();
    let current = page.detail.read().as_ref().map(|d| d.row.source.clone());
    let split = current.is_some();
    let adding = *page.adding.read();
    let (mut add_open, mut tab, mut status_line) = (page.adding, page.tab, page.status);
    let bulk_button = |verb: Bulk| {
        let picked = picked.clone();
        let n = picked.len();
        rsx! {
            button {
                class: if verb == Bulk::Remove { "btn small ghost src-remove" } else { "btn small ghost" },
                r#type: "button",
                "data-bulk": verb.key(),
                disabled: n == 0 || busy,
                onclick: move |_| confirm.set(Some((verb, picked.clone()))),
                if n > 0 { "{verb.verb()} {n}" } else { "{verb.verb()}" }
            }
        }
    };
    rsx! {
        div { class: "grid sources",
            section { class: "surface span-3",
                div { class: "row", span { class: "title", "Sources" } }
                div { class: "num", "data-health": "sources", "{lists.rows.len()}{more}" }
                p { class: "note", "{paused} paused." }
            }
            section { class: "surface span-3",
                div { class: "row", span { class: "title", "In, last day" } }
                div { class: "num", "data-health": "arrived", "{arrived}" }
                p { class: "note", "Items that arrived from them in the last day." }
            }
            section { class: "surface span-3",
                div { class: "row", span { class: "title", "Open" } }
                div { class: "num", "data-health": "open", "{open}" }
                p { class: "note", "Open items that came from them." }
            }
            section { class: "surface span-3",
                div { class: "row",
                    span { class: "title", "Failing" }
                    if failing > 0 {
                        span { class: "chip", "data-tone": "bad", "Needs a look" }
                    }
                }
                div { class: "num", "data-health": "failing", "{failing}" }
                p { class: "note", "Repositories the workers cannot read." }
            }
            Unpolled { page }
            section { class: if split { "surface span-7 src-list" } else { "surface span-12 src-list" }, aria_label: "Sources",
                div { class: "src-toolbar",
                    label { class: "search",
                        span { class: "sr-only", "Search sources" }
                        input {
                            id: "src-search",
                            r#type: "search",
                            placeholder: "Search sources",
                            autocomplete: "off",
                            value: "{query}",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |e| query.set(e.value()),
                        }
                    }
                    label { class: "sr-only", r#for: "src-state", "Status" }
                    select {
                        id: "src-state",
                        class: "field-select",
                        onchange: move |e| {
                            let v = e.value();
                            state.set(State::ALL.into_iter().find(|s| s.key() == v));
                        },
                        option { value: "", selected: state.read().is_none(), "Any status" }
                        for s in State::ALL {
                            option { key: "{s.key()}", value: s.key(), selected: *state.read() == Some(s), "{s.text()}" }
                        }
                    }
                    span { class: "src-spacer" }
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        "data-add-sources": "",
                        aria_expanded: if adding { "true" } else { "false" },
                        onclick: move |_| {
                            if page.lists.peek().connections.is_empty() {
                                status_line.set("Add a connection first: sources are read through one.".into());
                                tab.set(Tab::Connections);
                            } else {
                                add_open.set(!adding);
                            }
                        },
                        "Add sources"
                    }
                    {bulk_button(Bulk::Pause)}
                    {bulk_button(Bulk::Resume)}
                    {bulk_button(Bulk::Remove)}
                }
                BulkConfirm { page }
                if adding {
                    AddSources { page }
                }
                if !lists.loaded {
                    p { class: "note", role: "status", "Reading the team's sources." }
                } else if let Some(why) = &lists.error {
                    p { class: "field-error", "The sources are not known: {why}" }
                } else if lists.rows.is_empty() {
                    p { class: "title", "No sources yet" }
                    p { class: "note", "Add a connection, then add the repositories or projects it reads. Add and import reads them at once and brings every open issue to Triage." }
                } else {
                    div { class: "table-wrap",
                        table { class: "numbers src-table",
                            thead {
                                tr {
                                    th { scope: "col", class: "src-check",
                                        input {
                                            class: "row-mark",
                                            r#type: "checkbox",
                                            aria_label: "Select all shown sources",
                                            checked: every,
                                            onchange: {
                                                let ids: Vec<String> = shown.iter().map(|r| r.source.clone()).collect();
                                                move |_| {
                                                    let mut s = selected.write();
                                                    if every {
                                                        for i in &ids { s.remove(i); }
                                                    } else {
                                                        s.extend(ids.iter().cloned());
                                                    }
                                                }
                                            },
                                        }
                                    }
                                    th { scope: "col", "Source" }
                                    th { scope: "col", "Status" }
                                    th { scope: "col", "Rules" }
                                    th { scope: "col", "Imported, open" }
                                    th { scope: "col", "In, day" }
                                    th { scope: "col", "Last import" }
                                    th { scope: "col", "Last read" }
                                }
                            }
                            tbody {
                                for r in shown.iter().cloned() {
                                    {
                                        let s = status(&r);
                                        let why = zero_reason(&reading_of(store, &r, &s), None).map(|w| why_text(&w));
                                        let read_at = last_read(store, &r);
                                        let on = current.as_deref() == Some(r.source.as_str());
                                        let id = r.source.clone();
                                        let pick = r.source.clone();
                                        let marked = selected.read().contains(&r.source);
                                        rsx! {
                                            tr { key: "{r.source}", "data-source": "{r.source}", "data-state": s.state.key(), "data-current": if on { Some("") } else { None },
                                                td { class: "src-check",
                                                    input {
                                                        class: "row-mark",
                                                        r#type: "checkbox",
                                                        aria_label: "Select {r.source}",
                                                        checked: marked,
                                                        onchange: move |_| {
                                                            let mut s = selected.write();
                                                            if !s.remove(&pick) {
                                                                s.insert(pick.clone());
                                                            }
                                                        },
                                                    }
                                                }
                                                th { scope: "row",
                                                    button {
                                                        class: "src-open mono",
                                                        r#type: "button",
                                                        aria_current: if on { Some("true") } else { None },
                                                        onclick: move |_| page.open(store, id.clone()),
                                                        "{r.source}"
                                                    }
                                                    div { class: "note", "via {r.connection}" }
                                                }
                                                td {
                                                    StateChip { status: s }
                                                    if let Some(w) = why {
                                                        p { class: "note src-why", "data-why": "", "{w}" }
                                                    }
                                                }
                                                td { class: "src-rules", "{rules_text(&r)}" }
                                                td { "{s.open}" }
                                                td { "{s.arrived}" }
                                                td { if s.last_ms > 0.0 { "{since(s.last_ms, now)}" } else { "-" } }
                                                td {
                                                    if let Some(at) = read_at {
                                                        "{since(at, now)}"
                                                    } else {
                                                        span { title: "The gateway reports no read time for this source's vendor", "not reported" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if shown.is_empty() {
                        p { class: "note", "No source matches." }
                    }
                }
                if lists.next.is_some() {
                    div { class: "btns",
                        button { class: "btn small", r#type: "button", onclick: move |_| page.load(store, true), "Load more" }
                    }
                    if !query.read().is_empty() {
                        p { class: "note", "The search covers the sources loaded so far." }
                    }
                }
            }
            if split {
                if *page.editing.read() {
                    if let Some(d) = page.detail.read().clone() {
                        RulesPane { key: "{d.row.source}", page, detail: d, now }
                    }
                } else {
                    Detail { page, now }
                }
            }
        }
        p { class: "note spend-foot",
            "Imported counts the source's open items. Last import is when the latest item came in; last read is when its vendor's worker last polled, which the gateway reports per vendor. A source added paused is read once it is resumed. Failing means its worker got an error reading it on its last poll. A source with nothing imported says why."
        }
    }
}

#[component]
fn StateChip(status: Status) -> Element {
    let text = match (status.state, status.failing) {
        (State::Failing, Some(code)) => format!("{} (HTTP {code})", status.state.text()),
        (s, _) => s.text().to_string(),
    };
    let why = status.blocked.map(Blocked::text).unwrap_or_default();
    rsx! {
        span { class: "chip", "data-tone": status.state.tone(), "data-src-state": status.state.key(), title: "{why}", "{text}" }
    }
}

/// The second press of a bulk action, naming each source and the open items it holds.
#[component]
fn BulkConfirm(page: Page) -> Element {
    let store: Store = use_context();
    let mut confirm = page.confirm;
    let Some((verb, sources)) = confirm.read().clone() else {
        return rsx! {};
    };
    let lists = page.lists.read();
    let all = statuses(store, &lists.rows, &lists.workers);
    let rows: Vec<(String, u32)> = sources
        .iter()
        .map(|s| {
            let open = all
                .iter()
                .find(|(r, _)| &r.source == s)
                .map_or(0, |x| x.1.open);
            (s.clone(), open)
        })
        .collect();
    let c = bulk_confirm(verb, &rows);
    let rest = c.lines.len().saturating_sub(CONFIRM_SHOWN);
    rsx! {
        div { class: "src-confirm", role: "alertdialog", aria_labelledby: "src-confirm-title", aria_describedby: "src-confirm-does", "data-confirm": verb.key(),
            p { class: "title", id: "src-confirm-title", "{c.title}" }
            ul { class: "src-confirm-items",
                for l in c.lines.iter().take(CONFIRM_SHOWN) {
                    li { key: "{l}", class: "mono", "{l}" }
                }
                if rest > 0 {
                    li { class: "note", "and {rest} more" }
                }
            }
            p { class: "note", id: "src-confirm-does", "{c.note}" }
            div { class: "btns end",
                button { class: "btn small ghost", r#type: "button", onclick: move |_| confirm.set(None), "Cancel" }
                button {
                    class: if verb == Bulk::Remove { "btn small danger" } else { "btn small primary" },
                    r#type: "button",
                    "data-confirm-bulk": verb.key(),
                    onclick: move |_| page.run_bulk(store, verb, sources.clone()),
                    "{c.action}"
                }
            }
        }
    }
}

/// The open source: its fields, its actions, a dry run and the rules its worker reads.
#[component]
fn Detail(page: Page, now: f64) -> Element {
    let store: Store = use_context();
    let mut confirm = page.confirm;
    let Some(d) = page.detail.read().clone() else {
        return rsx! {};
    };
    let workers = page.lists.read().workers.clone();
    let group = page
        .lists
        .read()
        .connections
        .iter()
        .find(|c| c.name == d.row.connection)
        .map(|c| c.group.clone())
        .unwrap_or_default();
    let s = statuses(store, std::slice::from_ref(&d.row), &workers)
        .pop()
        .map(|x| x.1)
        .unwrap_or_else(|| status_of(&d.row, &[], &[]));
    let rules = match &d.choice.template {
        Some(t) if d.choice.overrides.is_empty() => format!("Template {t}"),
        Some(t) => format!("Template {t}, with overrides"),
        None => format!("{} of its own", d.choice.rules.len()),
    };
    let why =
        zero_reason(&reading_of(store, &d.row, &s), d.effective.as_deref()).map(|w| why_text(&w));
    let read_at = last_read(store, &d.row);
    let busy = *page.busy.read() || *page.dry.read() == Dry::Asking;
    let source = d.row.source.clone();
    let (pause, remove, dry) = (source.clone(), source.clone(), source.clone());
    let paused = d.row.paused;
    let effective = d
        .effective
        .as_ref()
        .map(|e| serde_json::to_string_pretty(e).unwrap_or_default());
    rsx! {
        section { class: "surface span-5 src-side", aria_labelledby: "src-side-title", "data-detail": "{source}",
            div { class: "row head",
                p { class: "title mono", id: "src-side-title", "{source}" }
                button { class: "btn small ghost", r#type: "button", aria_label: "Close the detail", onclick: move |_| page.close(), "Close" }
            }
            if let Some(b) = s.blocked {
                div { class: "src-unpolled-row", role: "alert", "data-blocked": "{d.row.connection}",
                    p { "{b.text()}." }
                    p { class: "note", "{b.fix(&group)}" }
                }
            }
            dl { class: "fields",
                dt { "Status" }
                dd { StateChip { status: s } }
                dt { "Connection" }
                dd { "{d.row.connection} ({d.row.vendor.label()})" }
                dt { "Access" }
                dd { if d.row.write { "Read and write back" } else { "Read only" } }
                dt { "Rules" }
                dd { "{rules}" }
                dt { "Open items" }
                dd { "{s.open}" }
                dt { "In, last day" }
                dd { "{s.arrived}" }
                dt { "Last import" }
                dd { "{ago(s.last_ms, now)}" }
                dt { "Last read" }
                dd {
                    if let Some(at) = read_at { "{since(at, now)}" } else { "not reported by the gateway" }
                }
                if let Some(w) = why {
                    dt { "Nothing imported" }
                    dd { "{w}" }
                }
                dt { "Changed" }
                dd { "{ago(d.row.changed_ms, now)}" }
            }
            div { class: "btns",
                button {
                    class: "btn small primary",
                    r#type: "button",
                    "data-edit-rules": "",
                    disabled: busy,
                    onclick: move |_| page.edit(true),
                    "Edit rules"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    "data-dry-run": "",
                    disabled: busy,
                    onclick: move |_| page.dry_run(store, dry.clone(), None),
                    "Dry run"
                }
                button {
                    class: "btn small",
                    r#type: "button",
                    disabled: busy,
                    onclick: move |_| confirm.set(Some((if paused { Bulk::Resume } else { Bulk::Pause }, vec![pause.clone()]))),
                    if paused { "Resume" } else { "Pause" }
                }
                button {
                    class: "btn small ghost src-remove",
                    r#type: "button",
                    disabled: busy,
                    onclick: move |_| confirm.set(Some((Bulk::Remove, vec![remove.clone()]))),
                    "Remove"
                }
            }
            DryResult { page, source: source.clone(), now }
            match effective {
                Some(json) => rsx! {
                    details { class: "src-effective",
                        summary { "Rules as the worker reads them ({d.effective.as_ref().map_or(0, Vec::len)})" }
                        pre { class: "src-pre", "{json}" }
                    }
                },
                None => rsx! {
                    p { class: "field-error", "These rules no longer resolve: its template may have changed. Edit them." }
                },
            }
        }
    }
}

/// The open source's dry run as it stands.
#[component]
fn DryResult(page: Page, source: String, now: f64) -> Element {
    match &*page.dry.read() {
        Dry::Idle => rsx! {},
        Dry::Asking => {
            rsx! { p { class: "note src-dry", role: "status", "Asking a worker for a read-only listing..." } }
        }
        Dry::Failed(why) => rsx! { p { class: "field-error src-dry", role: "alert", "{why}" } },
        Dry::Done(c) => match &c.report {
            Some(r) => rsx! { Report { source, report: r.clone(), check: c.clone(), now } },
            None => rsx! {},
        },
    }
}

/// What a dry run found: the verdict, each finding, and each rule's would-be imports.
#[component]
fn Report(source: String, report: CheckReport, check: Check, now: f64) -> Element {
    let r = report;
    let verdict = preview_verdict(&r);
    let trimmed = if r.trimmed { " Trimmed to fit." } else { "" };
    let rules = if check.draft {
        "unsaved rules"
    } else {
        "saved rules"
    };
    rsx! {
        div { class: "src-report", role: "region", aria_label: "Dry run result", "data-report": if r.ok { "ok" } else { "problems" },
            p { class: "src-verdict",
                span { class: "chip", "data-tone": if r.ok { "ok" } else { "bad" }, if r.ok { "Dry run passed" } else { "Dry run found problems" } }
                " {report_summary(&r)}."
            }
            match verdict {
                Verdict::Failed(t) => rsx! { p { class: "field-error", "data-preview": "failed", "{t}" } },
                Verdict::Empty => rsx! { p { class: "note", "data-preview": "empty", "The listing worked and no open issue matches these rules." } },
                Verdict::Found => rsx! {},
            }
            p { class: "note", "Read-only listing, {since(check.asked_ms, now)}; {rules}.{trimmed}" }
            if !r.findings.is_empty() {
                ul { class: "src-findings",
                    for (n, f) in r.findings.iter().enumerate() {
                        li { key: "{n}", "data-level": f.level.key(),
                            span { class: "chip", "data-tone": if f.level == Level::Error { "bad" } else { "watch" }, "{f.level.key()}" }
                            " {f.scope}: {f.message}"
                        }
                    }
                }
            }
            for (n, p) in r.rules.iter().enumerate() {
                {
                    let mut head = format!("{} · {}", p.rule, p.mode);
                    if p.skips_triage {
                        head.push_str(", no triage");
                    }
                    if let Some(cap) = p.cap {
                        head.push_str(&format!(" · cap {cap}, {} open", p.open_now));
                    }
                    let mut counts = format!("{} would come in", p.would_import_total);
                    if p.over_cap_total > 0 {
                        counts.push_str(&format!(", {} wait for the cap", p.over_cap_total));
                    }
                    if p.already_imported > 0 {
                        counts.push_str(&format!(", {} already in", p.already_imported));
                    }
                    let left = p.would_import_total.saturating_sub(p.would_import.len() as u32);
                    rsx! {
                        div { key: "{n}", class: "src-preview",
                            p { class: "src-preview-head", "{head}" }
                            p { class: "note", "{counts}." }
                            if !p.would_import.is_empty() {
                                ul { class: "src-picks",
                                    for i in p.would_import.iter() {
                                        li { key: "{i.issue}",
                                            match issue_link(&source, &i.issue) {
                                                Some(href) => rsx! { a { class: "mono", href: "{href}", target: "_blank", rel: "noopener noreferrer", "{i.issue}" } },
                                                None => rsx! { span { class: "mono", "{i.issue}" } },
                                            }
                                            " {i.title}"
                                            span { class: "hint",
                                                match &i.target {
                                                    Some(t) => rsx! { " · tier {i.tier} → {t}" },
                                                    None => rsx! { " · tier {i.tier} → no repository" },
                                                }
                                            }
                                        }
                                    }
                                    if left > 0 {
                                        li { class: "note", "and {left} more" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ConnectionsTab(page: Page) -> Element {
    let store: Store = use_context();
    let mut status = page.status;
    let mut name = use_signal(String::new);
    let mut vendor = use_signal(|| Vendor::Github);
    let group = use_signal(|| "default".to_string());
    let pool = use_signal(|| "default".to_string());
    let secret = use_signal(|| "none".to_string());
    let mut error = use_signal(String::new);
    let mut adding = use_signal(|| false);
    let mut access_for = use_signal(|| fixture("access"));
    let lists = page.lists.read().clone();
    let add = move |_| {
        let (n, g, p, s) = (
            name.peek().trim().to_string(),
            group.peek().trim().to_string(),
            pool.peek().trim().to_string(),
            secret.peek().trim().to_string(),
        );
        let why = [key_problem(&n), key_problem(&g), key_problem(&p)]
            .into_iter()
            .find(|w| !w.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| secret_problem(&s));
        if !why.is_empty() {
            error.set(why);
            return;
        }
        if *adding.peek() {
            return;
        }
        adding.set(true);
        error.set(String::new());
        let v = *vendor.peek();
        spawn(async move {
            let body = serde_json::json!({ "name": n, "vendor": v.key(), "group": g, "pool": p, "secret": s });
            let (o, _) = app::sources_call(store, "POST", "connections".into(), Some(body)).await;
            adding.set(false);
            if matches!(o, Outcome::Ok { .. }) {
                status.set(format!("Added the connection {n}."));
                name.set(String::new());
                page.load(store, false);
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let field =
        |id: &'static str, label: &'static str, hint: &'static str, mut value: Signal<String>| {
            rsx! {
                div { class: "field",
                    label { class: "field-label", r#for: "{id}", "{label}" }
                    input {
                        id: "{id}",
                        value: "{value}",
                        autocomplete: "off",
                        onfocus: move |_| typing(store, true),
                        onblur: move |_| typing(store, false),
                        oninput: move |e| value.set(e.value()),
                    }
                    if !hint.is_empty() {
                        span { class: "hint src-hint", "{hint}" }
                    }
                }
            }
        };
    let err = error.read().clone();
    rsx! {
        div { class: "grid sources",
            section { class: "surface span-12", aria_labelledby: "src-conn-title",
                p { class: "title", id: "src-conn-title", "Connections" }
                p { class: "note", "How the workers reach a vendor: which group reads it, which budget pool counts its requests, and how they sign in. Set access takes a token or a GitHub App here; it is sealed in this page to the group's worker keys." }
                if lists.connections.is_empty() {
                    p { class: "note", "No connections yet." }
                } else {
                    div { class: "table-wrap",
                        table { class: "numbers src-table",
                            thead {
                                tr {
                                    th { scope: "col", "Name" }
                                    th { scope: "col", "Vendor" }
                                    th { scope: "col", "Access" }
                                    th { scope: "col", "Workers" }
                                    th { scope: "col", "Group" }
                                    th { scope: "col", "Pool" }
                                    th { scope: "col", "Sources" }
                                    th { scope: "col", span { class: "sr-only", "Remove" } }
                                }
                            }
                            tbody {
                                for c in lists.connections.iter().cloned() {
                                    {
                                        let gone = c.name.clone();
                                        let opening = c.name.clone();
                                        let access = c.secret_text();
                                        let attention = c.attention(crate::net::now_ms());
                                        let workers = workers_text(lists.workers.get(&c.name));
                                        let blocked = blocked_of(lists.workers.get(&c.name));
                                        rsx! {
                                            tr { key: "{c.name}", "data-connection": "{c.name}",
                                                th { scope: "row", class: "mono", "{c.name}" }
                                                td { "{c.vendor.label()}" }
                                                td { "data-access": "{c.name}",
                                                    if c.sealed() { "{access}" } else { code { class: "mono", "{access}" } }
                                                    if let Some(a) = attention {
                                                        p { class: "field-error", "data-attention": "{c.name}", "{a}" }
                                                    }
                                                }
                                                td { "data-workers": "{c.name}", title: blocked.map(Blocked::text).unwrap_or_default(),
                                                    if blocked.is_some() {
                                                        span { class: "chip", "data-tone": "bad", "{workers}" }
                                                    } else {
                                                        "{workers}"
                                                    }
                                                }
                                                td { "{c.group}" }
                                                td { "{c.pool}" }
                                                td { "{c.active_sources} of {c.sources} active" }
                                                td { class: "btns",
                                                    button {
                                                        class: "btn small",
                                                        r#type: "button",
                                                        "data-set-access": "{c.name}",
                                                        aria_label: "Set access for the connection {c.name}",
                                                        onclick: move |_| access_for.set(Some(opening.clone())),
                                                        "Set access"
                                                    }
                                                    button {
                                                        class: "btn small ghost src-remove",
                                                        r#type: "button",
                                                        disabled: c.sources > 0,
                                                        title: if c.sources > 0 { "Remove its sources first" } else { "" },
                                                        aria_label: "Remove the connection {c.name}",
                                                        onclick: move |_| {
                                                            let gone = gone.clone();
                                                            spawn(async move {
                                                                let (o, _) = app::sources_call(store, "DELETE", format!("connections/{}", encode_component(&gone)), None).await;
                                                                status.set(if matches!(o, Outcome::Ok { .. }) { format!("Removed the connection {gone}.") } else { refusal_message(&o) });
                                                                page.load(store, false);
                                                            });
                                                        },
                                                        "Remove"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(name) = access_for.read().clone() {
                AccessPanel { key: "{name}", page, name, open: access_for }
            }
            section { class: "surface span-12 src-conn-form", aria_labelledby: "src-new-conn",
                p { class: "title", id: "src-new-conn", "New connection" }
                div { class: "src-form",
                    {field("src-conn-name", "Name", "Letters, digits, - and _.", name)}
                    div { class: "field",
                        label { class: "field-label", r#for: "src-conn-vendor", "Vendor" }
                        select {
                            id: "src-conn-vendor",
                            class: "field-select",
                            onchange: move |e| {
                                if let Some(v) = Vendor::parse(&e.value()) { vendor.set(v); }
                            },
                            for v in Vendor::ALL {
                                option { key: "{v.key()}", value: v.key(), selected: *vendor.read() == v, "{v.label()}" }
                            }
                        }
                    }
                    {field("src-conn-group", "Worker group", "The ingest workers that read its sources.", group)}
                    {field("src-conn-pool", "Budget pool", "Requests to the vendor are counted here.", pool)}
                    {field("src-conn-secret", "Secret", "none, then paste a token with Set access once it is added; or file: and a file name in the worker's secrets folder. Never the token itself here.", secret)}
                }
                if !err.is_empty() {
                    p { class: "field-error", role: "alert", "{err}" }
                }
                div { class: "btns",
                    button { class: "btn small primary", r#type: "button", "data-add-connection": "", disabled: *adding.read(), onclick: add, "Add connection" }
                }
            }
        }
    }
}

/// Set access for one connection: a token or a GitHub App, sealed in this page to the worker
/// keys of its group, and those keys. The tracker only ever holds the sealed form.
#[component]
fn AccessPanel(page: Page, name: String, open: Signal<Option<String>>) -> Element {
    let store: Store = use_context();
    let mut status = page.status;
    let mut use_app = use_signal(|| false);
    let mut token = use_signal(String::new);
    let app_id = use_signal(String::new);
    let installation = use_signal(String::new);
    let mut pem = use_signal(String::new);
    let mut key_line = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut expires = use_signal(String::new);
    // The keys whose fingerprints the person said they compared; another set asks again.
    let mut compared = use_signal(Vec::<String>::new);
    let mut checked_line = use_signal(String::new);
    // The key whose retirement waits for a choice, with what it could read.
    let mut retiring = use_signal(|| None::<(String, Option<Vec<String>>)>);
    let mut open = open;
    let lists = page.lists.read().clone();
    let Some(c) = lists.connections.iter().find(|c| c.name == name).cloned() else {
        return rsx! {};
    };
    let ids: Vec<String> = c.keys.iter().map(|k| k.id.clone()).collect();
    let confirmed = !ids.is_empty() && *compared.read() == ids;
    let line_fingerprint = key_line_fingerprint(&key_line.read());
    let line_confirmed =
        line_fingerprint.is_some() && *checked_line.read() == key_line.read().trim();
    let attention = c.attention(crate::net::now_ms());
    let unpinned = page
        .lists
        .read()
        .workers
        .get(&c.name)
        .map(|w| w.unpinned.clone())
        .unwrap_or_default();
    let github = c.vendor == Vendor::Github;
    let is_app = *use_app.read() && github;
    let (conn, group) = (c.clone(), c.group.clone());
    let shown_ids = ids.clone();
    let save = move |_| {
        if *busy.peek() || *compared.peek() != shown_ids {
            return;
        }
        let paste = if *use_app.peek() && github {
            Paste::App {
                id: app_id.peek().clone(),
                installation: installation.peek().clone(),
                key: pem.peek().clone(),
            }
        } else {
            Paste::Token(token.peek().clone())
        };
        let why = paste_problem(&conn, &paste);
        if !why.is_empty() {
            error.set(why);
            return;
        }
        let Some(team) = app::sources_team(store) else {
            error.set(access_message(&app::sources_access(store)));
            return;
        };
        let mut random = true;
        let body = {
            let mut fill = |b: &mut [u8]| random &= app::fill_random(b);
            sealed_body(&team, &conn, &paste, &mut fill)
        };
        // The plain secret leaves the page's state as soon as it is sealed.
        drop(paste);
        token.set(String::new());
        pem.set(String::new());
        let body = match body {
            _ if !random => {
                error.set(
                    "This browser gave no secure random numbers, so nothing was sealed or sent."
                        .into(),
                );
                return;
            }
            Err(e) => {
                error.set(e);
                return;
            }
            Ok(mut b) => {
                let day = expires.peek().trim().to_string();
                if !day.is_empty() {
                    b["expires"] = serde_json::Value::String(day);
                }
                b
            }
        };
        busy.set(true);
        error.set(String::new());
        let (n, keys) = (conn.name.clone(), conn.keys.len());
        spawn(async move {
            let path = format!("connections/{}/secret", encode_component(&n));
            let (o, _) = app::sources_call(store, "PUT", path, Some(body)).await;
            busy.set(false);
            if matches!(o, Outcome::Ok { .. }) {
                let to = if keys == 1 {
                    "1 worker key".to_string()
                } else {
                    format!("{keys} worker keys")
                };
                status.set(format!("Saved access for {n}, sealed to {to}. Its workers pick it up within a minute, with no restart."));
                open.set(None);
                page.load(store, false);
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let register_group = group.clone();
    let register = move |_| {
        let line = key_line.peek().trim().to_string();
        let why = key_line_problem(&line);
        if !why.is_empty() || *checked_line.peek() != line {
            error.set(why);
            return;
        }
        let g = register_group.clone();
        spawn(async move {
            let path = format!("worker-keys/{}", encode_component(&g));
            let (o, _) = app::sources_call(
                store,
                "POST",
                path,
                Some(serde_json::json!({ "key": line })),
            )
            .await;
            if matches!(o, Outcome::Ok { .. }) {
                key_line.set(String::new());
                error.set(String::new());
                status.set(format!("Registered a worker key for the group {g}."));
                page.load(store, false);
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let clear_conn = c.clone();
    let clear = move |_| {
        let c = clear_conn.clone();
        spawn(async move {
            let body = serde_json::json!({ "name": c.name, "vendor": c.vendor.key(), "group": c.group, "pool": c.pool, "secret": "none" });
            let (o, _) = app::sources_call(store, "POST", "connections".into(), Some(body)).await;
            if matches!(o, Outcome::Ok { .. }) {
                status.set(format!("Removed the pasted secret of {}.", c.name));
                open.set(None);
                page.load(store, false);
            } else {
                error.set(refusal_message(&o));
            }
        });
    };
    let err = error.read().clone();
    let hidden = |id: &'static str, label: &'static str, mut value: Signal<String>| {
        rsx! {
            div { class: "field",
                label { class: "field-label", r#for: "{id}", "{label}" }
                input {
                    id: "{id}",
                    value: "{value}",
                    autocomplete: "off",
                    spellcheck: "false",
                    onfocus: move |_| typing(store, true),
                    onblur: move |_| typing(store, false),
                    oninput: move |e| value.set(e.value()),
                }
            }
        }
    };
    rsx! {
        section { class: "surface span-12 src-access", aria_labelledby: "src-access-title", "data-access-panel": "{name}",
            div { class: "row head",
                p { class: "title", id: "src-access-title", "Access for {name}" }
                button { class: "btn small ghost", r#type: "button", aria_label: "Close access", onclick: move |_| open.set(None), "Close" }
            }
            p { class: "note", "Now: {c.secret_text()}. What you paste is sealed in this page to the worker keys below, so only those workers can open it. The tracker keeps it sealed and never shows it again, to anyone. Only an org admin can save it." }
            if let Some(a) = attention {
                p { class: "field-error", "data-attention": "", "{a}" }
            }
            if github {
                div { class: "chips", role: "radiogroup", aria_label: "How the workers sign in",
                    button { class: "chip", r#type: "button", role: "radio", aria_checked: if is_app { "false" } else { "true" }, "data-on": if is_app { None } else { Some("") }, onclick: move |_| use_app.set(false), "Token" }
                    button { class: "chip", r#type: "button", role: "radio", aria_checked: if is_app { "true" } else { "false" }, "data-on": if is_app { Some("") } else { None }, "data-app": "", onclick: move |_| use_app.set(true), "GitHub App" }
                }
            }
            div { class: "src-form",
                if is_app {
                    {hidden("src-app-id", "App id", app_id)}
                    {hidden("src-app-installation", "Installation (its number, or the organization or user it is on)", installation)}
                    div { class: "field",
                        label { class: "field-label", r#for: "src-app-key", "Private key (.pem)" }
                        textarea {
                            id: "src-app-key",
                            rows: "4",
                            value: "{pem}",
                            autocomplete: "off",
                            spellcheck: "false",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |e| pem.set(e.value()),
                        }
                    }
                } else {
                    div { class: "field",
                        label { class: "field-label", r#for: "src-token", "Token" }
                        input {
                            id: "src-token",
                            r#type: "password",
                            value: "{token}",
                            autocomplete: "off",
                            spellcheck: "false",
                            onfocus: move |_| typing(store, true),
                            onblur: move |_| typing(store, false),
                            oninput: move |e| token.set(e.value()),
                        }
                        span { class: "hint src-hint", "A fine-grained token with read access to the repositories' issues and metadata, and write access only where the source writes back." }
                    }
                }
            }
            div { class: "field",
                label { class: "field-label", r#for: "src-expires", "Expires on (optional)" }
                input {
                    id: "src-expires",
                    r#type: "date",
                    value: "{expires}",
                    oninput: move |e| expires.set(e.value()),
                }
                span { class: "hint src-hint", "The day {c.vendor.label()} stops accepting it. This page warns two weeks before." }
            }
            if !c.keys.is_empty() {
                label { class: "src-confirm",
                    input {
                        r#type: "checkbox",
                        "data-confirm-keys": "",
                        checked: confirmed,
                        onchange: move |e| compared.set(if e.checked() { ids.clone() } else { Vec::new() }),
                    }
                    "I compared each fingerprint below with its worker's output"
                }
            }
            div { class: "btns",
                button { class: "btn small primary", r#type: "button", "data-save-access": "", disabled: *busy.read() || !confirmed, onclick: save, "Seal and save" }
                if c.secret != "none" {
                    button { class: "btn small ghost", r#type: "button", "data-clear-access": "", onclick: clear, "Remove the secret" }
                }
            }
            p { class: "title", "Worker keys for the group {group}" }
            if c.keys.is_empty() {
                p { class: "note", "No worker of this group has registered a key yet. Run kbl-ingest key --file with the worker's key_file beside it, and paste the line it prints here. The quick start registers its worker's key by itself." }
            } else {
                ul { class: "src-keys",
                    for k in c.keys.iter().cloned() {
                        {
                            let (g, id) = (group.clone(), k.id.clone());
                            let sealed = c.sealed_to.as_ref().is_some_and(|to| to.contains(&k.id));
                            rsx! {
                                li { key: "{k.id}", "data-worker-key": "{k.id}",
                                    span { class: "mono", "{k.fingerprint}" }
                                    if c.sealed() {
                                        span { class: "note", if sealed { " can open the current secret" } else { " cannot open the current secret yet" } }
                                    }
                                    button {
                                        class: "btn small ghost src-remove",
                                        r#type: "button",
                                        aria_label: "Retire the worker key {k.fingerprint}",
                                        onclick: move |_| {
                                            let (g, id) = (g.clone(), id.clone());
                                            spawn(async move {
                                                let path = format!("worker-keys/{}", encode_component(&g));
                                                let (o, body) = app::sources_call(store, "GET", path, None).await;
                                                if matches!(o, Outcome::Ok { .. }) {
                                                    let opens = body.and_then(|b| parse_opens(&b).remove(&id));
                                                    retiring.set(Some((id, opens)));
                                                } else {
                                                    error.set(refusal_message(&o));
                                                }
                                            });
                                        },
                                        "Retire"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some((id, opens)) = retiring.read().clone() {
                {
                    let fingerprint = c.keys.iter().find(|k| k.id == id).map(|k| k.fingerprint.clone()).unwrap_or_default();
                    let rotate = match &opens {
                        Some(names) if names.is_empty() => "It could read no pasted secret.".to_string(),
                        Some(names) => format!("If it is lost or leaked, rotate at the vendor and paste again the secrets of: {}.", names.join(", ")),
                        None => "The tracker could not say which secrets it could read.".to_string(),
                    };
                    let retire = |force: bool| {
                        let (g, id) = (group.clone(), id.clone());
                        move |_| {
                            let (g, id) = (g.clone(), id.clone());
                            spawn(async move {
                                let force = if force { "?force=true" } else { "" };
                                let path = format!("worker-keys/{}/{}{force}", encode_component(&g), encode_component(&id));
                                let (o, _) = app::sources_call(store, "DELETE", path, None).await;
                                if matches!(o, Outcome::Ok { .. }) {
                                    retiring.set(None);
                                    error.set(String::new());
                                    status.set("Retired the worker key.".to_string());
                                } else {
                                    error.set(refusal_message(&o));
                                }
                                page.load(store, false);
                            });
                        }
                    };
                    let (plain, forced) = (retire(false), retire(true));
                    rsx! {
                        div { class: "src-retire", "data-retire": "{id}",
                            p { class: "note", "Retire {fingerprint}? {rotate}" }
                            div { class: "btns",
                                button { class: "btn small", r#type: "button", "data-retire-plain": "", onclick: plain, "Retire" }
                                button { class: "btn small", r#type: "button", "data-retire-force": "", onclick: forced, "Lost or leaked: retire now" }
                                button { class: "btn small ghost", r#type: "button", onclick: move |_| retiring.set(None), "Cancel" }
                            }
                        }
                    }
                }
            }
            if !unpinned.is_empty() {
                p { class: "field-error", "data-unpinned": "",
                    "A worker did not re-seal. Add to trusted_keys in its ingest.json, once they match their workers' output: "
                    span { class: "mono", {unpinned.join(", ")} }
                }
            }
            div { class: "src-form",
                {hidden("src-key-line", "Register a worker key (the line kbl-ingest key prints)", key_line)}
            }
            if let Some(f) = line_fingerprint.clone() {
                label { class: "src-confirm",
                    input {
                        r#type: "checkbox",
                        "data-confirm-line": "",
                        checked: line_confirmed,
                        onchange: move |e| checked_line.set(if e.checked() { key_line.peek().trim().to_string() } else { String::new() }),
                    }
                    "The worker printed the fingerprint "
                    span { class: "mono", "{f}" }
                }
            }
            div { class: "btns",
                button { class: "btn small", r#type: "button", "data-register-key": "", disabled: !line_confirmed, onclick: register, "Register key" }
            }
            if !err.is_empty() {
                p { class: "field-error", role: "alert", "{err}" }
            }
        }
    }
}

#[component]
fn TemplatesTab(page: Page) -> Element {
    let lists = page.lists.read().clone();
    // The template being edited, and whether it is new. The built-in log's `template=NAME` opens
    // one, and `template=new` a new one.
    let mut editing = use_signal(|| {
        fixture("template").filter(|n| n == "new").map(|_| {
            let blank = Template {
                name: String::new(),
                rules: Vec::new(),
            };
            (blank, true)
        })
    });
    let mut shown_once = use_signal(|| false);
    // The built-in log lists the templates after the tab opens.
    use_effect(move || {
        let l = page.lists.read();
        if !l.loaded || *shown_once.peek() {
            return;
        }
        shown_once.set(true);
        let named =
            fixture("template").and_then(|n| l.templates.iter().find(|t| t.name == n).cloned());
        if let Some(t) = named {
            editing.set(Some((t, false)));
        }
    });
    let open = editing.read().clone();
    let current = open.as_ref().map(|(t, _)| t.name.clone());
    rsx! {
        div { class: "grid sources",
            section { class: if open.is_some() { "surface span-7 src-list" } else { "surface span-12 src-list" }, aria_labelledby: "src-tpl-title",
                div { class: "row head",
                    p { class: "title", id: "src-tpl-title", "Rule templates" }
                    button {
                        class: "btn small primary",
                        r#type: "button",
                        "data-new-template": "",
                        onclick: move |_| editing.set(Some((Template { name: String::new(), rules: Vec::new() }, true))),
                        "New template"
                    }
                }
                p { class: "note", "Rules many sources share. A source names one and sets overrides on its rules; a template names no repository." }
                if lists.templates.is_empty() {
                    p { class: "note", "No templates yet." }
                } else {
                    ul { class: "src-templates",
                        for t in lists.templates.iter() {
                            {
                                let using = lists.rows.iter().filter(|r| r.template.as_deref() == Some(t.name.as_str())).count();
                                let json = serde_json::to_string_pretty(&t.rules).unwrap_or_default();
                                let edit = t.clone();
                                let on = current.as_deref() == Some(t.name.as_str());
                                rsx! {
                                    li { key: "{t.name}", "data-template": "{t.name}", "data-current": if on { Some("") } else { None },
                                        div { class: "src-tpl-row",
                                            details {
                                                summary {
                                                    span { class: "mono", "{t.name}" }
                                                    span { class: "note",
                                                        " {t.rules.len()} "
                                                        if t.rules.len() == 1 { "rule" } else { "rules" }
                                                        ", used by {using} "
                                                        if using == 1 { "source" } else { "sources" }
                                                        if lists.next.is_some() { " loaded so far" }
                                                    }
                                                }
                                                pre { class: "src-pre", "{json}" }
                                            }
                                            button {
                                                class: "btn small",
                                                r#type: "button",
                                                aria_label: "Edit the template {t.name}",
                                                onclick: move |_| editing.set(Some((edit.clone(), false))),
                                                "Edit"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some((t, new)) = open.clone() {
                TemplatePane { key: "{t.name}-{new}", page, template: t, new, editing }
            }
        }
    }
}
