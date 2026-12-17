//! The Artifacts tab's Code section (docs/design/spec-editor.md#call-graph): which symbols each
//! item changes, each repo's call graph in force, the items that link one symbol in common, and
//! the slice of the call graph around the links, drawn with the dependency graph's boxes (the
//! core places them) and listed under the drawing for anyone who does not see it. A symbol is
//! picked from a search of CI's graph or typed. Nothing here works out a call, and the routes
//! decide again on every write.

use std::collections::BTreeMap;

use dioxus::prelude::*;

use crate::app::{self, Store};
use crate::logic::code::{
    CodeLinkRow, LIMIT_QUERY, LIMIT_RESULTS, LIMIT_SYMBOL, SliceView, Symbols, analysis_text,
    call_lines, clip, code_controls, code_link_request, code_slice_request, code_symbols_request,
    code_unlink_request, index_text, left_out_text, no_hits_text, node_line, parse_symbols,
    path_lines, query_problem, slice_of, symbol_label, symbol_problem,
};
use crate::logic::feature_docs::DocsPage;
use crate::logic::feature_graph::{cell_x, cell_y, edge_path, extent, geometry};
use crate::logic::features::Control;
use crate::logic::plural;

use super::feature_dialogs::{Said, typing};
use super::feature_docs::{Act, Labelled, Pick, Submit, TextInput, dom_id, focus, send};
use super::panel::ItemLink;

/// A slice shown under its repo, or the sentence that says why it cannot be.
type Shown = Result<SliceView, String>;

#[component]
pub(super) fn CodeSection(feature: String, page: DocsPage) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let (link, search) = code_controls(
        true,
        page.closed,
        page.viewer.code_link,
        page.viewer.code_search,
    );
    let mut slices: Signal<BTreeMap<String, Shown>> = use_signal(BTreeMap::new);
    let mut asking: Signal<Option<String>> = use_signal(|| None);
    let code = page.code.clone();
    let f = feature.clone();
    let toggle = use_callback(move |repo: String| {
        if slices.read().contains_key(&repo) {
            slices.write().remove(&repo);
            return;
        }
        if asking.read().is_some() {
            return;
        }
        asking.set(Some(repo.clone()));
        let req = code_slice_request(&f, &repo);
        spawn(async move {
            let shown = match app::code_read(store, req).await {
                Ok(v) => slice_of(&v),
                Err(why) => Err(why),
            };
            if shown.is_ok() {
                said.set(format!(
                    "The call graph around the code linked in {repo} is shown."
                ));
            }
            slices.write().insert(repo, shown);
            asking.set(None);
        });
    });
    // The built-in log can open a repo's slice from the link it was opened with, for screenshots.
    #[cfg(feature = "fixture")]
    {
        let mut once = use_signal(|| false);
        use_effect(move || {
            if !once() {
                once.set(true);
                if let Some(r) = app::fixture_param("slice") {
                    toggle.call(r.replace("%2F", "/"));
                }
            }
        });
    }
    let links = code.links.len();
    rsx! {
        section { class: "docs-sec docs-code", "aria-labelledby": "docs-code-title",
            h4 { id: "docs-code-title", tabindex: "-1",
                "Code "
                span { class: "note", "({plural(links, \"link\", \"links\")})" }
            }
            p { class: "note",
                "An item that changes code another item's code calls, in one or two calls, waits for it. CI writes the call graph; KBL only reads it."
            }
            if code.repos.is_empty() {
                p { class: "empty", "This feature names no repo yet." }
            } else {
                ul { class: "plain-list code-repos",
                    for r in code.repos.clone() {
                        {
                            let rows: Vec<CodeLinkRow> = code.links.iter().filter(|l| l.repo == r.repo).cloned().collect();
                            let shown = slices.read().get(&r.repo).cloned();
                            let open = shown.is_some();
                            let busy = asking.read().as_deref() == Some(r.repo.as_str());
                            let failing = r.error.is_some() && r.index.is_none();
                            let repo = r.repo.clone();
                            let rid = dom_id(&r.repo);
                            rsx! {
                                li { key: "{r.repo}", class: "code-repo", "data-repo": "{r.repo}",
                                    div { class: "doc-head", strong { "{r.repo}" } }
                                    p { class: if failing { "doc-state doc-failing" } else { "doc-state note" }, "{index_text(&r)}" }
                                    p { class: "doc-state note", "{analysis_text(&r, rows.len())}" }
                                    if !rows.is_empty() {
                                        ul { class: "plain-list code-links",
                                            for l in rows.clone() {
                                                CodeLinkItem { key: "{l.item}-{l.symbol}", feature: feature.clone(), row: l, control: link.clone() }
                                            }
                                        }
                                    }
                                    if !rows.is_empty() && r.analysis.is_some() {
                                        div { class: "btns link-actions",
                                            button {
                                                class: "btn small",
                                                r#type: "button",
                                                id: "code-slice-{rid}",
                                                "aria-expanded": if open { "true" } else { "false" },
                                                "aria-disabled": busy.then_some("true"),
                                                aria_label: if open { format!("Hide the call graph around the code linked in {}", r.repo) } else { format!("Show the call graph around the code linked in {}", r.repo) },
                                                onclick: move |_| toggle.call(repo.clone()),
                                                if open { "Hide call graph" } else { "Show call graph" }
                                            }
                                        }
                                    }
                                    match shown {
                                        Some(Ok(v)) => rsx! { Slice { view: v } },
                                        Some(Err(why)) => rsx! { p { class: "note", role: "status", "{why}" } },
                                        None => rsx! {},
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !code.overlaps.is_empty() {
                ul { class: "plain-list docs-overlaps",
                    for o in code.overlaps.clone() {
                        li { key: "{o.a}-{o.b}-{o.symbol}", class: "note",
                            "{o.a} and {o.b} both change {symbol_label(&o.symbol)}."
                        }
                    }
                }
            }
            CodeForm { feature: feature.clone(), page: page.clone(), link, search }
        }
    }
}

/// One link: the item, the symbol it changes, who made it, and Remove.
#[component]
fn CodeLinkItem(feature: String, row: CodeLinkRow, control: Control) -> Element {
    let l = row;
    let by = match l.proposal {
        Some(q) => format!("accepted from L{q} by {}", l.by),
        None => format!("by {}", l.by),
    };
    rsx! {
        li { class: "code-link-row",
            ItemLink { id: l.item.clone() }
            " changes "
            code { title: "{l.symbol}", "{symbol_label(&l.symbol)}" }
            " "
            span { class: "note", "{by}" }
            " "
            Act {
                label: "Remove",
                aria: "Remove: {l.item} changes {l.symbol}",
                control,
                req: code_unlink_request(&feature, &l),
                done: "Code link removed.",
                focus: "code-unlink-{l.item}-{l.symbol}",
            }
        }
    }
}

/// A slice as the page shows it: why each code edge holds, the drawing, every call as a line,
/// and what was left out.
#[component]
fn Slice(view: SliceView) -> Element {
    let v = view;
    let paths = path_lines(&v);
    let calls = call_lines(&v);
    let left = left_out_text(&v);
    let cells: Vec<(u32, u32)> = v.nodes.iter().map(|n| (n.col, n.row)).collect();
    let (w, h) = extent(&cells);
    let short: String = v.commit.chars().take(7).collect();
    let edges: Vec<(String, String)> = v
        .edges
        .iter()
        .map(|&(caller, callee)| {
            let (a, b) = (&v.nodes[callee as usize], &v.nodes[caller as usize]);
            (
                format!("{caller}-{callee}"),
                edge_path((a.col, a.row), (b.col, b.row)),
            )
        })
        .collect();
    let not_in: Vec<String> = v
        .not_in_index
        .iter()
        .map(|n| format!("{} {}", n.item, symbol_label(&n.symbol)))
        .collect();
    rsx! {
        div { class: "code-slice",
            h5 { class: "docs-sub", "Around the linked code at {short}" }
            if paths.is_empty() {
                p { class: "note", "No linked symbol calls another within two calls." }
            } else {
                ul { class: "plain-list code-paths",
                    for (i, l) in paths.into_iter().enumerate() {
                        li { key: "{i}", "{l}" }
                    }
                }
            }
            if !v.nodes.is_empty() {
                div {
                    class: "graph-scroll code-scroll",
                    tabindex: "0",
                    role: "group",
                    aria_label: "Call graph of {v.repo}",
                    svg {
                        class: "graph-canvas code-graph",
                        width: "{w}",
                        height: "{h}",
                        view_box: "0 0 {w} {h}",
                        role: "img",
                        "aria-label": "Call graph of {v.repo}: {plural(v.nodes.len(), \"symbol\", \"symbols\")} and {plural(v.edges.len(), \"call\", \"calls\")}, listed below.",
                        defs {
                            marker {
                                id: "code-arrow",
                                view_box: "0 0 10 10",
                                ref_x: "9",
                                ref_y: "5",
                                marker_width: "8",
                                marker_height: "8",
                                orient: "auto-start-reverse",
                                path { d: "M0 0L10 5L0 10z", class: "arrowhead" }
                            }
                        }
                        for (key, d) in edges {
                            path { key: "{key}", class: "edge", d: "{d}", fill: "none", marker_end: "url(#code-arrow)" }
                        }
                        for (i, n) in v.nodes.iter().enumerate() {
                            g {
                                key: "{i}",
                                class: if n.items.is_empty() { "gnode code-node" } else { "gnode code-node code-linked" },
                                transform: "translate({cell_x(n.col)} {cell_y(n.row)})",
                                rect { class: "gbox", width: "{geometry::W}", height: "{geometry::H}", rx: "6" }
                                text { class: "gline1", x: "10", y: "20", "{clip(&n.label, 28)}" }
                                text { class: "gline2", x: "10", y: "38", "{clip(&node_line(n), 30)}" }
                                title { "{n.symbol}" }
                            }
                        }
                    }
                }
            }
            if !calls.is_empty() {
                details { class: "code-calls",
                    summary { "Every call drawn ({calls.len()})" }
                    ul { class: "plain-list",
                        for (i, l) in calls.into_iter().enumerate() {
                            li { key: "{i}", "{l}" }
                        }
                    }
                }
            }
            if !not_in.is_empty() {
                p { class: "note", "Not in the call graph, so no edge: {not_in.join(\"; \")}." }
            }
            if !left.is_empty() {
                p { class: "note code-left-out", role: "note", "{left}" }
            }
        }
    }
}

/// Which code an item changes: pick the item and the repo, search the repo's graph or type the
/// symbol, and link.
#[component]
fn CodeForm(feature: String, page: DocsPage, link: Control, search: Control) -> Element {
    let store: Store = use_context();
    let Said(mut said) = use_context();
    let items: Vec<(String, String)> = page
        .items
        .iter()
        .map(|i| (i.id.clone(), format!("{}  {}", i.id, i.title)))
        .collect();
    let repos: Vec<(String, String)> = page
        .code
        .repos
        .iter()
        .map(|r| (r.repo.clone(), r.repo.clone()))
        .collect();
    let first_item = items.first().map(|i| i.0.clone()).unwrap_or_default();
    let first_repo = repos.first().map(|r| r.0.clone()).unwrap_or_default();
    let item = use_signal(move || first_item);
    let repo = use_signal(move || first_repo);
    let mut query = use_signal(String::new);
    let mut symbol = use_signal(String::new);
    let mut found: Signal<Option<(String, Symbols)>> = use_signal(|| None);
    let mut search_err = use_signal(String::new);
    let mut searching = use_signal(|| false);
    let err = use_signal(String::new);
    let busy = use_signal(|| false);
    let f = feature.clone();
    let s = search.clone();
    let run = use_callback(move |()| {
        if !s.enabled {
            said.set(s.reason.clone());
            return;
        }
        let (r, q) = (repo.read().clone(), query.read().clone());
        let why = query_problem(&q);
        search_err.set(why.clone());
        if !why.is_empty() || searching() || r.is_empty() {
            return;
        }
        searching.set(true);
        let req = code_symbols_request(&f, &r, &q);
        spawn(async move {
            match app::code_read(store, req).await {
                Ok(v) => {
                    let got = parse_symbols(&v);
                    said.set(if got.hits.is_empty() {
                        no_hits_text(&r, &got)
                    } else {
                        format!("{} found.", plural(got.hits.len(), "symbol", "symbols"))
                    });
                    found.set(Some((r, got)));
                }
                Err(why) => search_err.set(why),
            }
            searching.set(false);
        });
    });
    // The built-in log can run a search from the link it was opened with, for screenshots.
    #[cfg(feature = "fixture")]
    {
        let mut once = use_signal(|| false);
        use_effect(move || {
            if !once() {
                once.set(true);
                if let Some(q) = app::fixture_param("search") {
                    query.set(q);
                    run.call(());
                }
            }
        });
    }
    let ready = link.enabled && !items.is_empty() && !repos.is_empty();
    let why_not = if !link.enabled {
        link.reason.clone()
    } else if repos.is_empty() {
        "The feature names no repo yet.".to_string()
    } else {
        "The feature needs an item first.".to_string()
    };
    let submit = if ready {
        Control::on()
    } else {
        Control::no(&why_not)
    };
    let none = || vec![(String::new(), "None yet".to_string())];
    let item_opts = if items.is_empty() { none() } else { items };
    let repo_opts = if repos.is_empty() { none() } else { repos };
    let hits = found.read().clone().filter(|(r, _)| *r == *repo.read());
    let search_off = !search.enabled || searching();
    let f = feature.clone();
    rsx! {
        form {
            class: "docs-form code-form",
            "aria-label": "Link an item to code",
            novalidate: true,
            onsubmit: move |e: FormEvent| {
                e.prevent_default();
                if !ready {
                    said.set(why_not.clone());
                    return;
                }
                let sym = symbol.read().clone();
                let why = symbol_problem(&sym);
                let mut err = err;
                err.set(why.clone());
                if !why.is_empty() {
                    focus("code-symbol");
                    return;
                }
                let req = code_link_request(&f, &item.read(), &repo.read(), &sym);
                send(store, said, err, busy, req, "Item linked to code.", move || symbol.set(String::new()));
            },
            h4 { "Which code an item changes" }
            Labelled { id: "code-item", label: "Item",
                Pick { id: "code-item", value: item, options: item_opts }
            }
            Labelled { id: "code-repo", label: "Repo",
                Pick { id: "code-repo", value: repo, options: repo_opts }
            }
            Labelled {
                id: "code-query",
                label: "Search the call graph",
                hint: format!("Symbols whose name, such as orders/retain, or full SCIP symbol starts with what you type. At most {LIMIT_RESULTS}."),
                input {
                    id: "code-query",
                    r#type: "search",
                    autocomplete: "off",
                    spellcheck: "false",
                    placeholder: "orders/retain",
                    maxlength: "{LIMIT_QUERY}",
                    "aria-describedby": "code-query-hint",
                    value: "{query}",
                    onfocus: move |_| typing(store, true),
                    onblur: move |_| typing(store, false),
                    oninput: move |e| query.set(e.value()),
                    onkeydown: move |e: KeyboardEvent| {
                        if e.key() == Key::Enter {
                            e.prevent_default();
                            run.call(());
                        }
                    },
                }
            }
            div { class: "btns",
                button {
                    class: "btn small",
                    r#type: "button",
                    id: "code-search",
                    "aria-disabled": search_off.then_some("true"),
                    "aria-describedby": (!search.enabled).then_some("code-search-why"),
                    onclick: move |_| run.call(()),
                    "Search"
                }
            }
            if !search.enabled {
                p { class: "note control-reason", id: "code-search-why", "{search.reason}" }
            }
            p { class: "field-error", role: "alert", "{search_err}" }
            if let Some((r, got)) = hits {
                if got.hits.is_empty() {
                    p { class: "note", "{no_hits_text(&r, &got)}" }
                } else {
                    ul { class: "plain-list code-hits", "aria-label": "Symbols found",
                        for (i, h) in got.hits.into_iter().enumerate() {
                            li { key: "{i}", class: "code-hit",
                                button {
                                    class: "btn small ghost",
                                    r#type: "button",
                                    aria_label: "Use {h.symbol}",
                                    onclick: {
                                        let sym = h.symbol.clone();
                                        move |_| {
                                            symbol.set(sym.clone());
                                            focus("code-symbol");
                                        }
                                    },
                                    "Use"
                                }
                                code { "{symbol_label(&h.symbol)}" }
                                span { class: "note", "{h.file}:{h.line}" }
                            }
                        }
                    }
                }
            }
            Labelled {
                id: "code-symbol",
                label: "Symbol",
                hint: "The full SCIP symbol. Pick one from the search, or type it.".to_string(),
                TextInput { id: "code-symbol", value: symbol, max: LIMIT_SYMBOL, hinted: true }
            }
            Submit { id: "code-link-submit", label: "Link item to code", control: submit, busy: busy(), err: err() }
        }
    }
}
