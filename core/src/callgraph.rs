//! The call graph CI writes for a commit, and what KBL derives from it
//! (docs/design/spec-editor.md#call-graph).
//!
//! CI runs a SCIP indexer and `kbl-tool code-index`, which turns the SCIP
//! index into a `kbl-callgraph/1` file ([`scip::to_callgraph`]): nodes (a
//! symbol, the file and line that define it) and caller-to-callee edges. It is
//! written to the branch [`INDEX_BRANCH`] as [`index_path`]. Neither KBL nor an
//! agent computes a call graph.
//!
//! [`parse`] is the one check of such a file, in ingest and in the tracker. It
//! refuses a file over [`MAX_INDEX_BYTES`], [`MAX_NODES`] or [`MAX_EDGES`], a
//! symbol over [`MAX_SYMBOL`] bytes, a duplicate node or edge and an edge to a
//! node that does not exist, each with an [`IndexCode`]; it never cuts.
//!
//! [`analyse`] is the pure function from a checked file and one feature's code
//! links to the `code_analysis_read` ingest writes: an edge "B waits for A"
//! where code B links calls code A links, in one or two calls; an overlap where
//! two items link one symbol; and the slice of the graph around the linked
//! symbols that the page draws. `kbl-tool code-edges` runs the same function on
//! a file and a link list, so anyone can check what ingest wrote.

pub mod scip;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::artifact::ArtifactId;
use crate::names::ItemId;
use crate::work::{CodeEdge, CodeOverlap, MAX_DOC_FIELD, MAX_SYMBOL, WorkRecord};

/// The `format` of a call-graph file.
pub const FORMAT_NAME: &str = "kbl-callgraph/1";
/// The `format` of a slice.
pub const SLICE_FORMAT: &str = "kbl-slice/1";
/// The branch CI writes call-graph files to.
pub const INDEX_BRANCH: &str = "kbl-index";
/// Largest call-graph file read, in bytes.
pub const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;
/// Most nodes a call-graph file may have.
pub const MAX_NODES: usize = 500_000;
/// Most edges a call-graph file may have.
pub const MAX_EDGES: usize = 2_000_000;
/// Most nodes a slice holds.
pub const MAX_SLICE_NODES: usize = 300;
/// Most edges a slice holds.
pub const MAX_SLICE_EDGES: usize = 1000;
/// Largest stored slice, in bytes.
pub const MAX_SLICE_BYTES: usize = 1024 * 1024;
/// How many calls out from a linked symbol the slice reaches, either way.
pub const SLICE_CALLS: usize = 2;
/// Most item pairs of each kind (edges, overlaps) one analysis carries.
pub const MAX_CODE_PAIRS: usize = 100;
/// Most linked symbols listed as not in the index.
pub const MAX_NOT_IN_INDEX: usize = 200;
/// Most results of a symbol search.
pub const MAX_SEARCH: usize = 50;
/// Most two-call steps the edge rule walks out from one linked symbol, so a
/// hub with many callees costs a bounded amount. Neighbours are walked in
/// symbol order, so the cut is the same on every run.
pub const MAX_WALK_PER_LINK: usize = 20_000;

/// Where CI writes the call graph of `commit` on [`INDEX_BRANCH`].
pub fn index_path(commit: &str) -> String {
    format!("index/{commit}.json")
}

/// Why a call-graph file was refused, as `code_index_read` records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexCode {
    /// No file for the commit on the index branch.
    NotFound,
    /// Over [`MAX_INDEX_BYTES`].
    TooLarge,
    /// Not UTF-8 text.
    NotText,
    /// Not JSON of the file's shape.
    BadSyntax,
    /// Another `format`, or a commit that is not a commit id.
    BadFormat,
    /// The file names another commit than the one it was read for.
    WrongCommit,
    TooManyNodes,
    TooManyEdges,
    /// A symbol over [`MAX_SYMBOL`] bytes.
    SymbolTooLong,
    /// An empty symbol, a control character, a file that is not a plain repo
    /// path, or a line of 0.
    BadNode,
    DuplicateNode,
    /// An edge to a node that does not exist.
    DanglingEdge,
    DuplicateEdge,
}

impl IndexCode {
    pub fn as_str(self) -> &'static str {
        match self {
            IndexCode::NotFound => "not_found",
            IndexCode::TooLarge => "too_large",
            IndexCode::NotText => "not_text",
            IndexCode::BadSyntax => "bad_syntax",
            IndexCode::BadFormat => "bad_format",
            IndexCode::WrongCommit => "wrong_commit",
            IndexCode::TooManyNodes => "too_many_nodes",
            IndexCode::TooManyEdges => "too_many_edges",
            IndexCode::SymbolTooLong => "symbol_too_long",
            IndexCode::BadNode => "bad_node",
            IndexCode::DuplicateNode => "duplicate_node",
            IndexCode::DanglingEdge => "dangling_edge",
            IndexCode::DuplicateEdge => "duplicate_edge",
        }
    }
}

/// A symbol and where it is defined: a repo-relative file and a line from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub symbol: String,
    pub file: String,
    pub line: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    format: String,
    commit: String,
    nodes: Vec<Node>,
    edges: Vec<(u32, u32)>,
}

/// A checked call graph: every node unique, every edge between two of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallGraph {
    pub commit: String,
    pub nodes: Vec<Node>,
    /// `(caller, callee)` by node index.
    pub edges: Vec<(u32, u32)>,
    /// Node indices in symbol order, for lookup and search.
    order: Vec<u32>,
}

/// A commit id: 40 lowercase hex digits.
pub fn commit_id(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A repo-relative path of plain segments, at most [`MAX_DOC_FIELD`] bytes.
fn plain_file(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_DOC_FIELD
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

/// A symbol a link or a node may name: not empty, at most [`MAX_SYMBOL`]
/// bytes, no control character.
pub fn check_symbol(symbol: &str) -> Result<(), IndexCode> {
    if symbol.is_empty() || symbol.chars().any(char::is_control) {
        return Err(IndexCode::BadNode);
    }
    if symbol.len() > MAX_SYMBOL {
        return Err(IndexCode::SymbolTooLong);
    }
    Ok(())
}

/// Checks a call-graph file read for `commit` (none: take the file's own).
/// Nothing is cut: a file over a limit or with a bad entry is refused whole.
pub fn parse(bytes: &[u8], commit: Option<&str>) -> Result<CallGraph, IndexCode> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Err(IndexCode::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| IndexCode::NotText)?;
    let wire: Wire = serde_json::from_str(text).map_err(|_| IndexCode::BadSyntax)?;
    if wire.format != FORMAT_NAME || !commit_id(&wire.commit) {
        return Err(IndexCode::BadFormat);
    }
    if commit.is_some_and(|c| c != wire.commit) {
        return Err(IndexCode::WrongCommit);
    }
    CallGraph::new(wire.commit, wire.nodes, wire.edges)
}

impl CallGraph {
    /// A graph of `nodes` and `edges`, checked as [`parse`] checks a file.
    pub fn new(
        commit: String,
        nodes: Vec<Node>,
        edges: Vec<(u32, u32)>,
    ) -> Result<Self, IndexCode> {
        if nodes.len() > MAX_NODES {
            return Err(IndexCode::TooManyNodes);
        }
        if edges.len() > MAX_EDGES {
            return Err(IndexCode::TooManyEdges);
        }
        for n in &nodes {
            check_symbol(&n.symbol)?;
            if !plain_file(&n.file) || n.line == 0 {
                return Err(IndexCode::BadNode);
            }
        }
        let mut order: Vec<u32> = (0..nodes.len() as u32).collect();
        order.sort_unstable_by(|a, b| nodes[*a as usize].symbol.cmp(&nodes[*b as usize].symbol));
        if order
            .windows(2)
            .any(|w| nodes[w[0] as usize].symbol == nodes[w[1] as usize].symbol)
        {
            return Err(IndexCode::DuplicateNode);
        }
        let n = nodes.len() as u32;
        if edges.iter().any(|(a, b)| *a >= n || *b >= n) {
            return Err(IndexCode::DanglingEdge);
        }
        let mut sorted = edges.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err(IndexCode::DuplicateEdge);
        }
        Ok(Self {
            commit,
            nodes,
            edges,
            order,
        })
    }

    /// The file as CI writes it: nodes in symbol order, edges sorted, so the
    /// same graph always gives the same bytes and digest.
    pub fn to_json(&self) -> Vec<u8> {
        let mut rank = vec![0u32; self.nodes.len()];
        for (r, i) in self.order.iter().enumerate() {
            rank[*i as usize] = r as u32;
        }
        let nodes: Vec<Node> = self
            .order
            .iter()
            .map(|i| self.nodes[*i as usize].clone())
            .collect();
        let mut edges: Vec<(u32, u32)> = self
            .edges
            .iter()
            .map(|(a, b)| (rank[*a as usize], rank[*b as usize]))
            .collect();
        edges.sort_unstable();
        let wire = Wire {
            format: FORMAT_NAME.into(),
            commit: self.commit.clone(),
            nodes,
            edges,
        };
        serde_json::to_vec(&wire).expect("plain data serializes")
    }

    /// The node that defines `symbol`.
    pub fn find(&self, symbol: &str) -> Option<u32> {
        self.order
            .binary_search_by(|i| self.nodes[*i as usize].symbol.as_str().cmp(symbol))
            .ok()
            .map(|at| self.order[at])
    }

    /// At most `max` (and at most [`MAX_SEARCH`]) nodes whose symbol, or its
    /// short name ([`symbol_label`]), starts with `prefix`, in symbol order.
    /// A person types `orders/retain`, not the SCIP package and version. One
    /// pass over the graph at most, which the tracker rate-limits.
    pub fn search(&self, prefix: &str, max: usize) -> Vec<&Node> {
        let max = max.min(MAX_SEARCH);
        // Whole-symbol prefixes are a range of the sorted order; the rest
        // need the pass.
        let start = self
            .order
            .partition_point(|i| self.nodes[*i as usize].symbol.as_str() < prefix);
        let by_symbol = self.order[start..]
            .iter()
            .take_while(|i| self.nodes[**i as usize].symbol.starts_with(prefix))
            .count();
        if by_symbol >= max {
            return self.order[start..start + max]
                .iter()
                .map(|i| &self.nodes[*i as usize])
                .collect();
        }
        self.order
            .iter()
            .map(|i| &self.nodes[*i as usize])
            .filter(|n| n.symbol.starts_with(prefix) || symbol_label(&n.symbol).starts_with(prefix))
            .take(max)
            .collect()
    }

    /// Callees and callers of each node, each list in symbol order.
    fn adjacency(&self) -> (Vec<Vec<u32>>, Vec<Vec<u32>>) {
        let mut rank = vec![0u32; self.nodes.len()];
        for (r, i) in self.order.iter().enumerate() {
            rank[*i as usize] = r as u32;
        }
        let mut out = vec![Vec::new(); self.nodes.len()];
        let mut inn = vec![Vec::new(); self.nodes.len()];
        for (a, b) in &self.edges {
            out[*a as usize].push(*b);
            inn[*b as usize].push(*a);
        }
        for list in out.iter_mut().chain(inn.iter_mut()) {
            list.sort_unstable_by_key(|i| rank[*i as usize]);
        }
        (out, inn)
    }
}

/// One item's link to one symbol.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CodeLink {
    pub item: ItemId,
    pub symbol: String,
}

/// A feature's code links in one repo, as the tracker lists them to ingest
/// and as `kbl-tool code-edges` reads them: with the links version the
/// analysis is made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeLinks {
    pub feature: ItemId,
    pub repo: String,
    pub links_version: u32,
    pub links: Vec<CodeLink>,
}

/// A slice node: a symbol, where it is defined, and the items that link it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceNode {
    pub symbol: String,
    pub file: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ItemId>,
}

/// Why an edge was derived: the call path from the waiting item's symbol to
/// the other's, one or two calls long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallPath {
    pub item: ItemId,
    pub on: ItemId,
    pub path: Vec<String>,
}

/// What a slice or an analysis left out over its caps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftOut {
    pub nodes: usize,
    pub edges: usize,
    pub pairs: usize,
    pub overlaps: usize,
    pub not_in_index: usize,
}

/// The part of a call graph around a feature's linked symbols, as the page
/// draws it, with the reason for each derived edge. Stored by digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub format: String,
    pub feature: ItemId,
    pub repo: String,
    pub commit: String,
    pub index: String,
    pub nodes: Vec<SliceNode>,
    /// `(caller, callee)` by slice node index.
    pub edges: Vec<(u32, u32)>,
    pub paths: Vec<CallPath>,
    /// Linked symbols the index does not define. They give no edge.
    pub not_in_index: Vec<CodeLink>,
    pub left_out: LeftOut,
}

/// Reads a stored slice back, refusing one over [`MAX_SLICE_BYTES`], over its
/// caps or with an edge to a node it does not hold.
pub fn parse_slice(bytes: &[u8]) -> Option<Slice> {
    if bytes.len() > MAX_SLICE_BYTES {
        return None;
    }
    let s: Slice = serde_json::from_slice(bytes).ok()?;
    let n = s.nodes.len() as u32;
    let ok = s.format == SLICE_FORMAT
        && s.nodes.len() <= MAX_SLICE_NODES
        && s.edges.len() <= MAX_SLICE_EDGES
        && s.paths.len() <= MAX_CODE_PAIRS
        && s.not_in_index.len() <= MAX_NOT_IN_INDEX
        && s.edges.iter().all(|(a, b)| *a < n && *b < n);
    ok.then_some(s)
}

/// A slice as the page draws it: each node placed by the dependency graph's
/// layout, a callee left of its callers, so what is called most deeply sits
/// in column 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SliceView {
    pub repo: String,
    pub commit: String,
    pub nodes: Vec<SliceViewNode>,
    /// `(caller, callee)` by node index, as in the slice.
    pub edges: Vec<(u32, u32)>,
    pub columns: u32,
    pub rows: u32,
    pub paths: Vec<CallPath>,
    pub not_in_index: Vec<CodeLink>,
    pub left_out: LeftOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SliceViewNode {
    pub symbol: String,
    /// The symbol's last part, the name a person reads.
    pub label: String,
    pub file: String,
    pub line: u32,
    pub items: Vec<ItemId>,
    pub col: u32,
    pub row: u32,
}

/// The short name of a SCIP symbol: its descriptors after the package and
/// version, without the closing `.`. A symbol with no spaces is its own name.
pub fn symbol_label(symbol: &str) -> &str {
    let last = symbol.rsplit(' ').next().unwrap_or(symbol);
    let last = last.strip_suffix('.').unwrap_or(last);
    if last.is_empty() { symbol } else { last }
}

/// Places a checked slice for the page ([`parse_slice`] first).
pub fn slice_view(slice: &Slice) -> SliceView {
    let ids: Vec<ItemId> = (0..slice.nodes.len())
        .map(|i| ItemId::new(format!("n{i}")).expect("a valid id"))
        .collect();
    // The layout puts a prerequisite left of what waits on it: a callee first.
    let links: Vec<(ItemId, ItemId)> = slice
        .edges
        .iter()
        .filter_map(|&(caller, callee)| {
            Some((
                ids.get(callee as usize)?.clone(),
                ids.get(caller as usize)?.clone(),
            ))
        })
        .collect();
    let layout = crate::graph::layout(&ids, &links);
    let nodes = slice
        .nodes
        .iter()
        .zip(&ids)
        .map(|(n, id)| {
            let cell = layout
                .cells
                .get(id)
                .copied()
                .unwrap_or(crate::graph::Cell { col: 0, row: 0 });
            SliceViewNode {
                symbol: n.symbol.clone(),
                label: symbol_label(&n.symbol).to_owned(),
                file: n.file.clone(),
                line: n.line,
                items: n.items.clone(),
                col: cell.col,
                row: cell.row,
            }
        })
        .collect();
    SliceView {
        repo: slice.repo.clone(),
        commit: slice.commit.clone(),
        nodes,
        edges: slice.edges.clone(),
        columns: layout.columns,
        rows: layout.rows,
        paths: slice.paths.clone(),
        not_in_index: slice.not_in_index.clone(),
        left_out: slice.left_out,
    }
}

/// What [`analyse`] gives: the record ingest writes and the slice it stores
/// first, whose digest the record names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub record: WorkRecord,
    pub slice: Slice,
    pub slice_bytes: Vec<u8>,
}

/// The pure function behind `code_analysis_read`, for one feature's links in
/// one repo against the checked graph of digest `index`.
///
/// - An edge "B waits for A" where a symbol B links calls a symbol A links,
///   directly or through one other function, and A and B link no symbol in
///   common: two items that link one symbol get an overlap instead, as two
///   items that change one doc do. A symbol the index does not define gives
///   nothing. The shortest path is the reason, ties broken by symbol order.
/// - Edges and overlaps are sorted and cut at [`MAX_CODE_PAIRS`] each, and
///   the slice counts what was cut.
/// - The slice is the linked symbols, the functions on the reasons' paths, and
///   then the neighbourhood out to [`SLICE_CALLS`] calls either way, in symbol
///   order, cut at [`MAX_SLICE_NODES`] nodes and [`MAX_SLICE_EDGES`] edges.
pub fn analyse(graph: &CallGraph, index: &str, links: &CodeLinks) -> Analysis {
    // Which items link each symbol, and which linked symbols the index has.
    let mut by_symbol: BTreeMap<&str, BTreeSet<&ItemId>> = BTreeMap::new();
    for l in &links.links {
        by_symbol.entry(&l.symbol).or_default().insert(&l.item);
    }
    let mut linked: BTreeMap<u32, &BTreeSet<&ItemId>> = BTreeMap::new();
    let mut not_in_index = Vec::new();
    for (symbol, items) in &by_symbol {
        match graph.find(symbol) {
            Some(n) => {
                linked.insert(n, items);
            }
            None => not_in_index.extend(items.iter().map(|item| CodeLink {
                item: (*item).clone(),
                symbol: (*symbol).to_owned(),
            })),
        }
    }

    // Overlaps: any two items that link one symbol, in the index or not.
    let mut overlap_pairs: BTreeSet<(&ItemId, &ItemId)> = BTreeSet::new();
    for items in by_symbol.values() {
        let list: Vec<&&ItemId> = items.iter().collect();
        for (i, a) in list.iter().enumerate() {
            for b in &list[i + 1..] {
                overlap_pairs.insert((**a, **b));
            }
        }
    }

    // Edges: the best path from a waiter's symbol to a prerequisite's.
    let (out, inn) = graph.adjacency();
    let sym = |n: u32| graph.nodes[n as usize].symbol.as_str();
    let mut best: BTreeMap<(&ItemId, &ItemId), Vec<u32>> = BTreeMap::new();
    for &s in linked.keys() {
        let mut walked = 0;
        'walk: for &x in &out[s as usize] {
            if x != s {
                consider(graph, &[s, x], &linked, &overlap_pairs, &mut best);
            }
            for &c in &out[x as usize] {
                walked += 1;
                if walked > MAX_WALK_PER_LINK {
                    break 'walk;
                }
                if c != s && c != x && x != s {
                    consider(graph, &[s, x, c], &linked, &overlap_pairs, &mut best);
                }
            }
        }
    }
    let pairs_total = best.len();
    let paths: Vec<(&(&ItemId, &ItemId), &Vec<u32>)> = best.iter().take(MAX_CODE_PAIRS).collect();
    let edges: Vec<CodeEdge> = paths
        .iter()
        .map(|((b, a), _)| CodeEdge {
            item: (*b).clone(),
            on: (*a).clone(),
        })
        .collect();
    let overlaps: Vec<CodeOverlap> = overlap_pairs
        .iter()
        .take(MAX_CODE_PAIRS)
        .map(|(a, b)| CodeOverlap {
            a: (*a).clone(),
            b: (*b).clone(),
        })
        .collect();

    // The slice: linked symbols, path functions, then the neighbourhood.
    let mut chosen: Vec<u32> = Vec::new();
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut nodes_wanted = 0usize;
    let mut take = |n: u32, chosen: &mut Vec<u32>, seen: &mut BTreeSet<u32>| {
        if seen.insert(n) {
            nodes_wanted += 1;
            if chosen.len() < MAX_SLICE_NODES {
                chosen.push(n);
            }
        }
    };
    let mut start: Vec<u32> = linked.keys().copied().collect();
    start.sort_unstable_by(|a, b| sym(*a).cmp(sym(*b)));
    for &n in &start {
        take(n, &mut chosen, &mut seen);
    }
    for (_, path) in &paths {
        for &n in path.iter() {
            take(n, &mut chosen, &mut seen);
        }
    }
    let mut level = start;
    for _ in 0..SLICE_CALLS {
        let mut next = Vec::new();
        for &n in &level {
            for &m in out[n as usize].iter().chain(&inn[n as usize]) {
                if !seen.contains(&m) {
                    take(m, &mut chosen, &mut seen);
                    next.push(m);
                }
            }
        }
        if chosen.len() >= MAX_SLICE_NODES {
            break;
        }
        level = next;
    }
    let at: BTreeMap<u32, u32> = chosen
        .iter()
        .enumerate()
        .map(|(i, n)| (*n, i as u32))
        .collect();
    let mut slice_edges: Vec<(u32, u32)> = Vec::new();
    let mut edges_total = 0usize;
    for &n in &chosen {
        for &m in &out[n as usize] {
            if let Some(&j) = at.get(&m) {
                edges_total += 1;
                if slice_edges.len() < MAX_SLICE_EDGES {
                    slice_edges.push((at[&n], j));
                }
            }
        }
    }
    let slice_nodes: Vec<SliceNode> = chosen
        .iter()
        .map(|n| {
            let node = &graph.nodes[*n as usize];
            SliceNode {
                symbol: node.symbol.clone(),
                file: node.file.clone(),
                line: node.line,
                items: linked
                    .get(n)
                    .map(|s| s.iter().map(|i| (*i).clone()).collect())
                    .unwrap_or_default(),
            }
        })
        .collect();
    let not_total = not_in_index.len();
    not_in_index.truncate(MAX_NOT_IN_INDEX);
    let slice = Slice {
        format: SLICE_FORMAT.into(),
        feature: links.feature.clone(),
        repo: links.repo.clone(),
        commit: graph.commit.clone(),
        index: index.to_owned(),
        nodes: slice_nodes,
        edges: slice_edges,
        paths: paths
            .iter()
            .map(|((b, a), path)| CallPath {
                item: (*b).clone(),
                on: (*a).clone(),
                path: path.iter().map(|n| sym(*n).to_owned()).collect(),
            })
            .collect(),
        not_in_index,
        left_out: LeftOut {
            nodes: nodes_wanted.saturating_sub(MAX_SLICE_NODES),
            edges: edges_total.saturating_sub(MAX_SLICE_EDGES),
            pairs: pairs_total.saturating_sub(MAX_CODE_PAIRS),
            overlaps: overlap_pairs.len().saturating_sub(MAX_CODE_PAIRS),
            not_in_index: not_total.saturating_sub(MAX_NOT_IN_INDEX),
        },
    };
    let slice_bytes = serde_json::to_vec(&slice).expect("plain data serializes");
    let record = WorkRecord::CodeAnalysisRead {
        item: links.feature.clone(),
        repo: links.repo.clone(),
        index: index.to_owned(),
        links_version: links.links_version,
        edges,
        overlaps,
        slice: ArtifactId::of(&slice_bytes).as_str().to_owned(),
    };
    Analysis {
        record,
        slice,
        slice_bytes,
    }
}

/// Keeps `path` as the reason for each pair it joins when it is better than
/// the one kept: shorter, or as short and first in symbol order.
fn consider<'a>(
    graph: &CallGraph,
    path: &[u32],
    linked: &BTreeMap<u32, &BTreeSet<&'a ItemId>>,
    overlaps: &BTreeSet<(&'a ItemId, &'a ItemId)>,
    best: &mut BTreeMap<(&'a ItemId, &'a ItemId), Vec<u32>>,
) {
    let (from, to) = (path[0], path[path.len() - 1]);
    let (Some(waiters), Some(prereqs)) = (linked.get(&from), linked.get(&to)) else {
        return;
    };
    let sym = |n: &u32| graph.nodes[*n as usize].symbol.as_str();
    for b in waiters.iter() {
        for a in prereqs.iter() {
            if a == b || overlaps.contains(&((*a).min(*b), (*a).max(*b))) {
                continue;
            }
            let better = best.get(&(*b, *a)).is_none_or(|old| {
                (old.len(), old.iter().map(sym).collect::<Vec<_>>())
                    > (path.len(), path.iter().map(sym).collect::<Vec<_>>())
            });
            if better {
                best.insert((*b, *a), path.to_vec());
            }
        }
    }
}

/// `kbl-tool code-edges`: checks the call-graph file `index` and runs
/// [`analyse`] on it with `links`, as ingest does. The record is what ingest
/// writes for the same file and links.
pub fn code_edges(index: &[u8], links: &CodeLinks) -> Result<Analysis, IndexCode> {
    let graph = parse(index, None)?;
    let digest = ArtifactId::of(index);
    Ok(analyse(&graph, digest.as_str(), links))
}

#[cfg(test)]
mod tests;
