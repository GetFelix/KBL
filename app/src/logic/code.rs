//! A feature's code on the Artifacts tab (docs/design/spec-editor.md#call-graph): which code
//! symbols its items change, each repo's call graph in force, the items that link one symbol in
//! common, and the slice of the call graph around the links. A port of the web page's code.ts.
//! The call graph is CI's, ingest reads it and kbl-core derives the edges; the page places a
//! slice with the core's `slice_view` and works out nothing about calls itself.

use serde::Deserialize;
use serde_json::{Value, json};

use super::features::{Control, Request};
use super::plain::plain;
use super::{count, plural};

/// The caps the fold and the routes enforce (core/src/work.rs, core/src/callgraph.rs).
pub const LIMIT_SYMBOL: usize = 256;
pub const LIMIT_QUERY: usize = 256;
pub const LIMIT_RESULTS: usize = 50;

/// Why ingest could not read a repo's call graph, by the code it wrote.
pub fn index_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "not_found" => "CI has written no call graph for this commit yet",
        "too_large" => "the call graph is over 16 MiB",
        "not_text" => "the call graph is not a text file",
        "bad_syntax" => "the call graph does not parse",
        "bad_format" => "the file is not a kbl-callgraph/1 file",
        "wrong_commit" => "the file names another commit",
        "too_many_nodes" => "the call graph has more than 500,000 symbols",
        "too_many_edges" => "the call graph has more than 2,000,000 calls",
        "symbol_too_long" => "a symbol in the call graph is over 256 bytes",
        "bad_node" => "a symbol in the call graph is empty or holds a control character",
        "duplicate_node" => "the call graph names one symbol twice",
        "duplicate_edge" => "the call graph names one call twice",
        "dangling_edge" => "the call graph has a call to a symbol it does not hold",
        _ => return None,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeIndex {
    pub commit: String,
    pub symbols: u64,
    pub edges: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeError {
    pub code: String,
    pub commit: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeAnalysis {
    pub edges: u64,
    pub overlaps: u64,
}

/// One repo the feature's items change: the graph in force, a newer read that failed, and
/// whether the derived edges are current.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeRepo {
    pub repo: String,
    pub index: Option<CodeIndex>,
    pub error: Option<CodeError>,
    pub analysis: Option<CodeAnalysis>,
    pub analysed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeLinkRow {
    pub item: String,
    pub title: Option<String>,
    pub repo: String,
    pub symbol: String,
    pub by: String,
    /// The link proposal it was accepted from, if any.
    pub proposal: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeOverlap {
    pub a: String,
    pub b: String,
    pub symbol: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodePage {
    pub repos: Vec<CodeRepo>,
    pub links: Vec<CodeLinkRow>,
    pub overlaps: Vec<CodeOverlap>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(plain)
}

fn n(v: &Value, k: &str) -> Option<u64> {
    v.get(k).and_then(Value::as_u64)
}

fn list<'a>(v: Option<&'a Value>, k: &str) -> impl Iterator<Item = &'a Value> {
    v.and_then(|c| c.get(k))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn commit_like(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Reads the `code` part of the tracker's docs answer. A tracker older than the call graph sends
/// none: an empty page.
pub fn parse_code(c: Option<&Value>) -> CodePage {
    let repos = list(c, "repos")
        .filter_map(|r| {
            let repo = s(r, "repo")?;
            let index = r.get("index").and_then(|i| {
                let commit = s(i, "commit").filter(|c| commit_like(c))?;
                s(i, "digest")?;
                Some(CodeIndex {
                    commit,
                    symbols: n(i, "symbols")?,
                    edges: n(i, "edges")?,
                })
            });
            let error = r.get("error").and_then(|e| {
                Some(CodeError {
                    code: s(e, "code")?,
                    commit: s(e, "commit")?,
                })
            });
            let analysis = r.get("analysis").and_then(|a| {
                s(a, "slice")?;
                Some(CodeAnalysis {
                    edges: n(a, "edges")?,
                    overlaps: n(a, "overlaps")?,
                })
            });
            Some(CodeRepo {
                repo,
                index,
                error,
                analysis,
                analysed: r.get("analysed").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect();
    let links = list(c, "links")
        .filter_map(|l| {
            Some(CodeLinkRow {
                item: s(l, "item")?,
                title: s(l, "title"),
                repo: s(l, "repo")?,
                symbol: s(l, "symbol")?,
                by: s(l, "by").unwrap_or_default(),
                proposal: n(l, "proposal"),
            })
        })
        .collect();
    let overlaps = list(c, "overlaps")
        .filter_map(|o| {
            Some(CodeOverlap {
                a: s(o, "a")?,
                b: s(o, "b")?,
                symbol: s(o, "symbol")?,
            })
        })
        .collect();
    CodePage {
        repos,
        links,
        overlaps,
    }
}

/// The short name of a SCIP symbol, as the core's `symbol_label`: its last part, without the
/// closing `.`.
pub fn symbol_label(symbol: &str) -> &str {
    let last = symbol.rsplit(' ').next().unwrap_or(symbol);
    let short = last.strip_suffix('.').unwrap_or(last);
    if short.is_empty() { symbol } else { short }
}

fn short(c: &str) -> String {
    c.chars().take(7).collect()
}

/// What the page says of a repo's call graph: the commit in force, or why the last read failed.
pub fn index_text(r: &CodeRepo) -> String {
    let failed = r.error.as_ref().map(|e| {
        format!(
            "The last read at {} failed: {}.",
            short(&e.commit),
            index_error(&e.code).unwrap_or(&e.code)
        )
    });
    let Some(i) = &r.index else {
        return failed.unwrap_or_else(|| {
            "No call graph read yet. CI writes one for each commit on the default branch to the kbl-index branch.".into()
        });
    };
    let read = format!(
        "Call graph of {}: {} symbols, {} calls.",
        short(&i.commit),
        count(i.symbols as usize),
        count(i.edges as usize)
    );
    match failed {
        Some(f) => format!("{read} {f} The older graph stays in force."),
        None => read,
    }
}

/// Whether the derived code edges are current: none to make, made for these links, or not yet.
pub fn analysis_text(r: &CodeRepo, links: usize) -> String {
    if links == 0 {
        return "No item links code in this repo.".into();
    }
    if r.index.is_none() {
        return "Code edges wait for a call graph.".into();
    }
    match (&r.analysis, r.analysed) {
        (Some(a), true) => format!(
            "{} and {} from the latest links.",
            plural(a.edges as usize, "code edge", "code edges"),
            plural(a.overlaps as usize, "overlap", "overlaps")
        ),
        _ => "Ingest has not yet worked out the code edges for the latest links.".into(),
    }
}

fn controls_in(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}'))
}

/// Why a symbol cannot be linked as typed, or ''. The fold checks again.
pub fn symbol_problem(symbol: &str) -> String {
    let s = symbol.trim();
    if s.is_empty() {
        return "Enter a symbol, or search for one.".into();
    }
    if s.len() > LIMIT_SYMBOL {
        return format!("A symbol is at most {LIMIT_SYMBOL} bytes.");
    }
    if controls_in(s) {
        return "A symbol has no control characters.".into();
    }
    String::new()
}

/// Why a search cannot be sent as typed, or ''.
pub fn query_problem(query: &str) -> String {
    if controls_in(query) {
        return "A search has no control characters.".into();
    }
    if query.len() > LIMIT_QUERY {
        return format!("A search is at most {LIMIT_QUERY} bytes.");
    }
    String::new()
}

const CODE: &str = "/v1/work/features/code";

pub fn code_link_request(feature: &str, item: &str, repo: &str, symbol: &str) -> Request {
    Request {
        path: format!("{CODE}/link"),
        body: json!({ "feature": feature, "item": item, "repo": repo, "symbol": symbol.trim() }),
    }
}

pub fn code_unlink_request(feature: &str, l: &CodeLinkRow) -> Request {
    Request {
        path: format!("{CODE}/unlink"),
        body: json!({ "feature": feature, "item": l.item, "repo": l.repo, "symbol": l.symbol }),
    }
}

pub fn code_symbols_request(feature: &str, repo: &str, query: &str) -> Request {
    Request {
        path: format!("{CODE}/symbols"),
        body: json!({ "feature": feature, "repo": repo, "query": query }),
    }
}

pub fn code_slice_request(feature: &str, repo: &str) -> Request {
    Request {
        path: format!("{CODE}/slice"),
        body: json!({ "feature": feature, "repo": repo }),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SymbolHit {
    pub symbol: String,
    pub file: String,
    pub line: u64,
}

/// A search answer: whether the repo has a graph, and at most 50 symbols.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Symbols {
    pub indexed: bool,
    pub hits: Vec<SymbolHit>,
}

pub fn parse_symbols(b: &Value) -> Symbols {
    let hits = list(Some(b), "symbols")
        .filter_map(|h| {
            Some(SymbolHit {
                symbol: s(h, "symbol")?,
                file: s(h, "file")?,
                line: n(h, "line")?,
            })
        })
        .take(LIMIT_RESULTS)
        .collect();
    Symbols {
        indexed: b.get("index").and_then(|i| s(i, "commit")).is_some(),
        hits,
    }
}

/// What the page says when a search found nothing.
pub fn no_hits_text(repo: &str, s: &Symbols) -> String {
    if s.indexed {
        "No symbol starts with that.".into()
    } else {
        format!(
            "{repo} has no call graph yet, so there is nothing to search. Type the symbol instead."
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct SliceNode {
    pub symbol: String,
    pub label: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub line: u64,
    #[serde(default)]
    pub items: Vec<String>,
    pub col: u32,
    pub row: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct CallPath {
    pub item: String,
    pub on: String,
    pub path: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct NotInIndex {
    pub item: String,
    pub symbol: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LeftOut {
    pub nodes: u64,
    pub edges: u64,
    pub pairs: u64,
    pub overlaps: u64,
    pub not_in_index: u64,
}

/// A slice as the core's `slice_view` places it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct SliceView {
    pub repo: String,
    pub commit: String,
    pub nodes: Vec<SliceNode>,
    pub edges: Vec<(u32, u32)>,
    #[serde(default)]
    pub paths: Vec<CallPath>,
    #[serde(default)]
    pub not_in_index: Vec<NotInIndex>,
    #[serde(default)]
    pub left_out: LeftOut,
}

/// The slice in the tracker's answer, placed by the core, or why it cannot be shown.
pub fn slice_of(answer: &Value) -> Result<SliceView, String> {
    let Some(slice) = answer.get("slice").filter(|s| !s.is_null()) else {
        return Err("Ingest has not worked out the code edges for these links yet.".into());
    };
    let placed = kbl_wasm::slice_view(&slice.to_string());
    parse_slice_view(&placed)
        .ok_or_else(|| "The tracker answered with a slice this page does not read.".into())
}

/// The core's `slice_view` answer, or None for a slice the core refused or a shape this build
/// does not read.
pub fn parse_slice_view(text: &str) -> Option<SliceView> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    let mut s: SliceView = serde_json::from_value(v).ok()?;
    let n = s.nodes.len() as u32;
    if s.edges.iter().any(|&(a, b)| a >= n || b >= n) {
        return None;
    }
    s.repo = plain(&s.repo);
    for x in &mut s.nodes {
        x.symbol = plain(&x.symbol);
        x.label = plain(&x.label);
        x.file = plain(&x.file);
        x.items.iter_mut().for_each(|i| *i = plain(i));
    }
    for p in &mut s.paths {
        p.item = plain(&p.item);
        p.on = plain(&p.on);
        p.path.iter_mut().for_each(|x| *x = plain(x));
    }
    for x in &mut s.not_in_index {
        x.item = plain(&x.item);
        x.symbol = plain(&x.symbol);
    }
    Some(s)
}

/// Each derived edge's reason as a line: who waits for whom, through which calls.
pub fn path_lines(v: &SliceView) -> Vec<String> {
    v.paths
        .iter()
        .map(|p| {
            let calls: Vec<&str> = p.path.iter().map(|s| symbol_label(s)).collect();
            format!("{} waits for {}: {}.", p.item, p.on, calls.join(" calls "))
        })
        .collect()
}

/// Each call in the slice as a line, for anyone who does not see the drawing.
pub fn call_lines(v: &SliceView) -> Vec<String> {
    v.edges
        .iter()
        .map(|&(a, b)| {
            format!(
                "{} calls {}.",
                v.nodes[a as usize].label, v.nodes[b as usize].label
            )
        })
        .collect()
}

/// What the slice left out over its caps, in words, or ''.
pub fn left_out_text(v: &SliceView) -> String {
    let l = v.left_out;
    let mut parts = Vec::new();
    let mut more = |n: u64, one: &str, many: &str| {
        if n > 0 {
            parts.push(format!(
                "{} more {}",
                count(n as usize),
                if n == 1 { one } else { many }
            ));
        }
    };
    more(l.nodes, "symbol", "symbols");
    more(l.edges, "call", "calls");
    more(l.pairs, "code edge", "code edges");
    more(l.overlaps, "overlap", "overlaps");
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "Left out to keep it bounded: {}. If the feature links too many symbols, narrow them to the ones its items change.",
        parts.join(", ")
    )
}

/// The second line of a box: the items that link it, or where it is.
pub fn node_line(n: &SliceNode) -> String {
    if n.items.is_empty() {
        format!("{}:{}", n.file, n.line)
    } else {
        n.items.join(", ")
    }
}

/// `s` cut to `max` characters, ending in an ellipsis when cut.
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

/// Whether linking and searching code are open to this person, with the sentence that says why
/// not.
pub fn code_controls(
    signed_in: bool,
    closed: bool,
    code_link: bool,
    code_search: bool,
) -> (Control, Control) {
    if !signed_in {
        return (
            Control::no("Sign in to act."),
            Control::no("Sign in to act."),
        );
    }
    let search = if code_search {
        Control::on()
    } else {
        Control::no("Only a viewer and above can search the code.")
    };
    let link = if closed {
        Control::no("This feature is closed.")
    } else if code_link {
        Control::on()
    } else {
        Control::no("Only a triager or above can link items to code.")
    };
    (link, search)
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

    fn page() -> CodePage {
        parse_code(Some(&json!({
            "repos": [
                {"repo": "GetFelix/KBL", "index": {"commit": C, "digest": "b-x", "symbols": 48213, "edges": 120394, "at": 9},
                 "error": null, "analysis": {"at": 10, "edges": 1, "overlaps": 2, "slice": "b-y"}, "analysed": true},
                {"repo": "GetFelix/felix", "index": {"commit": "not hex", "digest": "b", "symbols": 1, "edges": 1},
                 "error": {"code": "bad_format", "commit": C, "at": 3}, "analysis": null, "analysed": false},
                {"no": "repo"}
            ],
            "links": [
                {"item": "fv-3", "title": "List\u{202e} views", "repo": "GetFelix/KBL", "symbol": "scip-rust cargo kbl-app 0.1.0 ui/sidebar/Sidebar#render().", "by": "gabriel", "proposal": null},
                {"item": "fv-4", "repo": "GetFelix/KBL", "symbol": "x", "by": "agent", "proposal": 3},
                {"item": "bad"}
            ],
            "overlaps": [{"a": "fv-3", "b": "fv-4", "symbol": "x"}, {"a": 1}]
        })))
    }

    #[test]
    fn the_code_part_reads_leniently_and_plainly() {
        let p = page();
        assert_eq!(p.repos.len(), 2);
        assert_eq!(p.links.len(), 2);
        assert_eq!(p.overlaps.len(), 1);
        assert_eq!(p.links[0].title.as_deref(), Some("List views"));
        assert_eq!(p.links[1].proposal, Some(3));
        assert_eq!(
            p.repos[1].index, None,
            "an index with no 40-hex commit is not one"
        );
        assert_eq!(parse_code(None), CodePage::default());
    }

    #[test]
    fn a_repo_says_which_graph_is_in_force_and_what_failed() {
        let p = page();
        assert_eq!(
            index_text(&p.repos[0]),
            "Call graph of 7c1e9a4: 48,213 symbols, 120,394 calls."
        );
        assert_eq!(
            index_text(&p.repos[1]),
            "The last read at 7c1e9a4 failed: the file is not a kbl-callgraph/1 file."
        );
        let mut both = p.repos[0].clone();
        both.error = p.repos[1].error.clone();
        assert!(index_text(&both).ends_with("The older graph stays in force."));
        assert!(index_text(&CodeRepo::default()).starts_with("No call graph read yet."));
        assert_eq!(
            analysis_text(&p.repos[0], 2),
            "1 code edge and 2 overlaps from the latest links."
        );
        assert_eq!(
            analysis_text(&p.repos[0], 0),
            "No item links code in this repo."
        );
        assert_eq!(
            analysis_text(&p.repos[1], 1),
            "Code edges wait for a call graph."
        );
    }

    #[test]
    fn a_symbol_reads_as_its_last_part() {
        assert_eq!(
            symbol_label("scip-rust cargo kbl-app 0.1.0 ui/sidebar/Sidebar#render()."),
            "ui/sidebar/Sidebar#render()"
        );
        assert_eq!(symbol_label("plain"), "plain");
        assert_eq!(symbol_label("a ."), "a .");
    }

    #[test]
    fn symbols_and_searches_are_checked_before_they_go() {
        assert_eq!(symbol_problem("  "), "Enter a symbol, or search for one.");
        assert_eq!(
            symbol_problem(&"x".repeat(257)),
            "A symbol is at most 256 bytes."
        );
        assert_eq!(
            symbol_problem("a\u{7}b"),
            "A symbol has no control characters."
        );
        assert_eq!(symbol_problem(" ok "), "");
        assert_eq!(query_problem(""), "");
        assert_eq!(query_problem("a\nb"), "A search has no control characters.");
        assert_eq!(code_link_request("f", "i", "r", " s ").body["symbol"], "s");
    }

    #[test]
    fn who_may_link_and_search_code() {
        let (l, s) = code_controls(false, false, true, true);
        assert_eq!(
            (l.reason.as_str(), s.reason.as_str()),
            ("Sign in to act.", "Sign in to act.")
        );
        let (l, s) = code_controls(true, true, true, true);
        assert_eq!(l.reason, "This feature is closed.");
        assert!(s.enabled, "a closed feature can still be searched");
        let (l, s) = code_controls(true, false, false, false);
        assert_eq!(l.reason, "Only a triager or above can link items to code.");
        assert_eq!(s.reason, "Only a viewer and above can search the code.");
    }

    #[test]
    fn a_search_answer_keeps_at_most_fifty_hits() {
        let hits: Vec<Value> = (0..60)
            .map(|i| json!({"symbol": format!("s{i}"), "file": "a.rs", "line": i}))
            .collect();
        let s = parse_symbols(&json!({"index": {"commit": C}, "symbols": hits}));
        assert_eq!(s.hits.len(), 50);
        assert!(s.indexed);
        let none = parse_symbols(&json!({"index": null, "symbols": []}));
        assert_eq!(
            no_hits_text("GetFelix/KBL", &none),
            "GetFelix/KBL has no call graph yet, so there is nothing to search. Type the symbol instead."
        );
    }

    #[test]
    fn the_core_places_a_stored_slice_and_the_page_says_it_in_words() {
        let slice = json!({
            "format": "kbl-slice/1", "feature": "f-views", "repo": "GetFelix/KBL", "commit": C, "index": "b-x",
            "nodes": [
                {"symbol": "p a 1 views/save().", "file": "views.rs", "line": 4, "items": ["fv-1"]},
                {"symbol": "p a 1 log/append().", "file": "log.rs", "line": 9},
                {"symbol": "p a 1 views/list().", "file": "views.rs", "line": 30, "items": ["fv-3"]}
            ],
            "edges": [[0, 1], [2, 1]],
            "paths": [{"item": "fv-3", "on": "fv-1", "path": ["p a 1 views/list().", "p a 1 log/append()."]}],
            "not_in_index": [],
            "left_out": {"nodes": 2, "edges": 0, "pairs": 1, "overlaps": 0, "not_in_index": 0}
        });
        let v = slice_of(&json!({"repo": "GetFelix/KBL", "slice": slice})).expect("a slice");
        assert_eq!(v.nodes.len(), 3);
        assert!(
            v.nodes[1].col < v.nodes[0].col,
            "a callee sits left of its caller"
        );
        assert_eq!(
            path_lines(&v),
            ["fv-3 waits for fv-1: views/list() calls log/append()."]
        );
        assert_eq!(call_lines(&v)[0], "views/save() calls log/append().");
        assert_eq!(
            left_out_text(&v),
            "Left out to keep it bounded: 2 more symbols, 1 more code edge. If the feature links too many symbols, narrow them to the ones its items change."
        );
        assert_eq!(node_line(&v.nodes[1]), "log.rs:9");
        assert_eq!(
            slice_of(&json!({"slice": null})).unwrap_err(),
            "Ingest has not worked out the code edges for these links yet."
        );
        assert!(slice_of(&json!({"slice": {"format": "other"}})).is_err());
        assert_eq!(clip("abcdef", 4), "abc…");
    }
}
