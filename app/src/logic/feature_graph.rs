//! The dependency graph of one feature, as the page reads it: the fold's layout and readings
//! (wasm `feature_graph_json`), the filters, the fold of finished work, the list form and the
//! words for each wait. Layout, critical path, chains and ready order are decided in kbl-core;
//! nothing here recomputes them. Ported from the TypeScript page's `feature-graph.ts`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Deserialize;

use super::plain::plain;
use super::views::{parse_query, write_query};

/// What a node's status is called: the fold's stage, with a failed check and a stale item told
/// apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GraphStatus {
    Ready,
    Held,
    Blocked,
    Done,
    Closed,
    Stale,
    Failed,
    NeedsYou,
    InReview,
    Triage,
    Proposed,
}

/// Every status, in the order the filter lists them.
pub const STATUSES: [GraphStatus; 11] = [
    GraphStatus::Ready,
    GraphStatus::Held,
    GraphStatus::Blocked,
    GraphStatus::Done,
    GraphStatus::Closed,
    GraphStatus::Stale,
    GraphStatus::Failed,
    GraphStatus::NeedsYou,
    GraphStatus::InReview,
    GraphStatus::Triage,
    GraphStatus::Proposed,
];

impl GraphStatus {
    pub fn key(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Held => "held",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Closed => "closed",
            Self::Stale => "stale",
            Self::Failed => "failed",
            Self::NeedsYou => "needs_you",
            Self::InReview => "in_review",
            Self::Triage => "triage",
            Self::Proposed => "proposed",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        STATUSES.into_iter().find(|x| x.key() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Held => "Held",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
            Self::Closed => "Closed",
            Self::Stale => "Stale",
            Self::Failed => "Failed",
            Self::NeedsYou => "Needs you",
            Self::InReview => "In review",
            Self::Triage => "Triage",
            Self::Proposed => "Proposed",
        }
    }

    /// A shape beside the word, so a status never rests on colour alone.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Ready => "●",
            Self::Held => "‖",
            Self::Blocked => "■",
            Self::Done => "✓",
            Self::Closed => "–",
            Self::Stale => "↻",
            Self::Failed => "✗",
            Self::NeedsYou => "?",
            Self::InReview => "◐",
            Self::Triage => "·",
            Self::Proposed => "+",
        }
    }

    /// Whether the status is finished work.
    pub fn finished(self) -> bool {
        matches!(self, Self::Done | Self::Closed)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct DerivedWait {
    pub item: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct GraphNode {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub holder: Option<String>,
    #[serde(default)]
    pub needs: Option<String>,
    /// On a dependency cycle, which the layout leaves out.
    #[serde(default)]
    pub cycle: bool,
    /// Only waits, directly or not, on a cycle.
    #[serde(default)]
    pub behind_cycle: bool,
    #[serde(default)]
    pub col: u32,
    #[serde(default)]
    pub row: u32,
    /// Open items it holds back, directly or through others.
    #[serde(default)]
    pub holds: u32,
    #[serde(default)]
    pub critical: bool,
    /// The open items that must finish first, as far back as the chain goes.
    #[serde(default)]
    pub chain: Option<Vec<String>>,
    /// What holds it back now.
    #[serde(default)]
    pub waits: Vec<String>,
    /// What it waits on that is under another feature.
    #[serde(default)]
    pub outside: Option<Vec<String>>,
    /// The waits that came from docs and not from `depends on`, each with its reason.
    #[serde(default)]
    pub waits_derived: Vec<DerivedWait>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    #[default]
    Hard,
    Derived,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct GraphEdge {
    /// The prerequisite.
    pub from: String,
    /// The item that waits.
    pub to: String,
    #[serde(default)]
    pub kind: EdgeKind,
    /// Why a derived edge holds `to` back.
    #[serde(default)]
    pub reason: Option<String>,
    /// Still holds `to` back.
    #[serde(default)]
    pub held: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct FeatureGraph {
    pub id: String,
    #[serde(default)]
    pub cyclic: Vec<String>,
    #[serde(default)]
    pub behind_cycle: Vec<String>,
    #[serde(default)]
    pub critical: Vec<String>,
    #[serde(default)]
    pub ready: Vec<String>,
    #[serde(default)]
    pub nodes: Vec<GraphNode>,
    #[serde(default)]
    pub edges: Vec<GraphEdge>,
    #[serde(default)]
    pub edges_omitted: u32,
}

/// The tab a feature's page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeatureTab {
    #[default]
    Overview,
    /// The spec file open in the editor, with its outline and decisions beside it.
    Spec,
    Graph,
    Artifacts,
}

/// The graph drawn, or the same nodes as rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphMode {
    #[default]
    Graph,
    List,
}

/// What the page keeps of the graph tab: which tab, which form, the filters and the selected
/// node. All of it is in the address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphView {
    pub tab: FeatureTab,
    pub mode: GraphMode,
    pub status: Option<GraphStatus>,
    pub blocked: bool,
    pub critical: bool,
    pub node: Option<String>,
}

impl GraphView {
    pub fn filtered(&self) -> bool {
        self.status.is_some() || self.blocked || self.critical
    }

    pub fn unfiltered(&self) -> Self {
        Self {
            status: None,
            blocked: false,
            critical: false,
            ..self.clone()
        }
    }
}

/// Most nodes drawn before finished work folds into one node per run of it.
pub const MAX_DRAWN: usize = 80;

/// The fold's graph of a feature, with every title as plain text. None for an id that is no
/// feature, or an answer that does not read.
pub fn parse_graph(json: &str) -> Option<FeatureGraph> {
    let mut g: FeatureGraph = serde_json::from_str::<Option<FeatureGraph>>(json).ok()??;
    for n in &mut g.nodes {
        n.title = plain(&n.title);
        n.holder = n.holder.as_deref().map(plain);
        for d in &mut n.waits_derived {
            d.reason = plain(&d.reason);
        }
    }
    for e in &mut g.edges {
        e.reason = e.reason.as_deref().map(plain);
    }
    Some(g)
}

/// A node's status: finished work first, then a failed check, a stale one, then the fold's stage.
pub fn status_of(n: &GraphNode) -> GraphStatus {
    match n.stage.as_deref() {
        Some("done") => return GraphStatus::Done,
        Some("closed") => return GraphStatus::Closed,
        _ => {}
    }
    if n.needs.as_deref() == Some("check_failed") {
        return GraphStatus::Failed;
    }
    if n.stale {
        return GraphStatus::Stale;
    }
    n.stage
        .as_deref()
        .and_then(GraphStatus::from_key)
        .unwrap_or(GraphStatus::Triage)
}

/// The open items an item waits on, in words: "waits for t1, t2" and what is under another
/// feature.
pub fn wait_text(n: &GraphNode) -> String {
    let mut parts = Vec::new();
    let derived: Vec<&str> = n.waits_derived.iter().map(|d| d.item.as_str()).collect();
    let hard: Vec<&str> = n
        .waits
        .iter()
        .map(String::as_str)
        .filter(|w| !derived.contains(w))
        .collect();
    if !hard.is_empty() {
        parts.push(format!("waits for {} (depends on)", hard.join(", ")));
    }
    let mut seen = HashSet::new();
    for d in &n.waits_derived {
        if seen.insert(d.item.as_str()) {
            parts.push(format!("waits for {} (derived: {})", d.item, d.reason));
        }
    }
    if n.cycle {
        parts.push("is on a dependency cycle".into());
    } else if n.behind_cycle {
        parts.push("waits on a dependency cycle".into());
    }
    if let Some(out) = n.outside.as_ref().filter(|o| !o.is_empty()) {
        let lead = if n.waits.is_empty() {
            "waits for "
        } else {
            "and "
        };
        parts.push(format!("{lead}{}, under another feature", out.join(", ")));
    }
    parts.join(" ")
}

/// The sentence a screen reader hears for a node.
pub fn node_label(n: &GraphNode) -> String {
    let st = status_of(n);
    [
        format!("{}: {}", n.id, n.title),
        st.label().to_string(),
        n.holder
            .as_ref()
            .map(|h| format!("held by {h}"))
            .unwrap_or_default(),
        wait_text(n),
        if n.holds > 0 {
            format!("holds back {}", n.holds)
        } else {
            String::new()
        },
        if n.critical {
            "on the critical path".into()
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ")
}

/// The nodes the filters keep. A status filter and the two switches all must match.
pub fn shown<'a>(g: &'a FeatureGraph, v: &GraphView) -> Vec<&'a GraphNode> {
    g.nodes
        .iter()
        .filter(|n| {
            let st = status_of(n);
            v.status.is_none_or(|s| s == st)
                && (!v.blocked || st == GraphStatus::Blocked)
                && (!v.critical || n.critical)
        })
        .collect()
}

/// The statuses some node has, for the filter's choices, in the order of `STATUSES`.
pub fn statuses_in(g: &FeatureGraph) -> Vec<GraphStatus> {
    let have: HashSet<GraphStatus> = g.nodes.iter().map(status_of).collect();
    STATUSES.into_iter().filter(|s| have.contains(s)).collect()
}

/// The filters in words, or empty.
pub fn filter_text(v: &GraphView) -> String {
    let mut parts = Vec::new();
    if let Some(s) = v.status {
        parts.push(format!("status {}", s.label().to_lowercase()));
    }
    if v.blocked {
        parts.push("blocked only".into());
    }
    if v.critical {
        parts.push("critical path only".into());
    }
    parts.join(", ")
}

/// One box in the drawing: a node, or a run of finished items folded into one.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub id: String,
    pub col: u32,
    pub row: u32,
    /// The node, or None for a folded run.
    pub node: Option<GraphNode>,
    /// The finished items a folded cell stands for, in id order.
    pub folded: Vec<String>,
}

/// A link as drawn, between cells.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnEdge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub reason: Option<String>,
    pub held: bool,
}

/// What is drawn: the cells, the links between them and how many links the fold left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub nodes: Vec<Cell>,
    pub edges: Vec<DrawnEdge>,
    pub omitted: u32,
}

/// The id a folded run is drawn under.
const FOLDED: &str = "folded:";

/// The cells and links to draw for the nodes `keep` leaves. Past `MAX_DRAWN` the finished items
/// fold: each run of finished items that touch one another becomes one cell with a count, unless
/// the person opened it (`opened`).
pub fn drawn(g: &FeatureGraph, keep: &[&GraphNode], opened: &BTreeSet<String>) -> Drawn {
    let kept: HashSet<&str> = keep.iter().map(|n| n.id.as_str()).collect();
    let fold = keep.len() > MAX_DRAWN;
    let done: BTreeSet<&str> = keep
        .iter()
        .filter(|n| status_of(n).finished())
        .map(|n| n.id.as_str())
        .collect();
    // Union the finished items that touch, so a run folds as one.
    let mut root: HashMap<&str, &str> = done.iter().map(|&d| (d, d)).collect();
    fn find<'a>(root: &mut HashMap<&'a str, &'a str>, x: &'a str) -> &'a str {
        let mut r = x;
        while root[r] != r {
            r = root[r];
        }
        root.insert(x, r);
        r
    }
    for e in &g.edges {
        if let (Some(&a), Some(&b)) = (done.get(e.from.as_str()), done.get(e.to.as_str())) {
            let (ra, rb) = (find(&mut root, a), find(&mut root, b));
            root.insert(ra, rb);
        }
    }
    let mut runs: HashMap<&str, Vec<&str>> = HashMap::new();
    if fold {
        for &id in &done {
            let r = find(&mut root, id);
            runs.entry(r).or_default().push(id);
        }
    }
    let mut folding = |id: &str| -> Option<String> {
        if !fold {
            return None;
        }
        let &id = done.get(id)?;
        let r = find(&mut root, id);
        let run = runs.get(r)?;
        (!run.iter().any(|m| opened.contains(*m))).then(|| format!("{FOLDED}{}", run[0]))
    };

    let mut nodes: Vec<Cell> = Vec::new();
    let mut placed: HashMap<String, usize> = HashMap::new();
    for n in keep {
        let Some(f) = folding(&n.id) else {
            nodes.push(Cell {
                id: n.id.clone(),
                col: n.col,
                row: n.row,
                node: Some((*n).clone()),
                folded: Vec::new(),
            });
            continue;
        };
        if let Some(&i) = placed.get(&f) {
            let at = &mut nodes[i];
            at.folded.push(n.id.clone());
            if (n.col, n.row) < (at.col, at.row) {
                at.col = n.col;
                at.row = n.row;
            }
        } else {
            placed.insert(f.clone(), nodes.len());
            nodes.push(Cell {
                id: f,
                col: n.col,
                row: n.row,
                node: None,
                folded: vec![n.id.clone()],
            });
        }
    }
    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    for e in &g.edges {
        if !kept.contains(e.from.as_str()) || !kept.contains(e.to.as_str()) {
            continue;
        }
        let from = folding(&e.from).unwrap_or_else(|| e.from.clone());
        let to = folding(&e.to).unwrap_or_else(|| e.to.clone());
        if from == to || !seen.insert((from.clone(), to.clone())) {
            continue;
        }
        edges.push(DrawnEdge {
            from,
            to,
            kind: e.kind,
            reason: e.reason.clone(),
            held: e.held,
        });
    }
    Drawn {
        nodes,
        edges,
        omitted: g.edges_omitted,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKey {
    Ready,
    Blocked,
    Held,
    Done,
    Other,
}

impl GroupKey {
    pub fn key(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Blocked => "blocked",
            Self::Held => "held",
            Self::Done => "done",
            Self::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Blocked => "Blocked",
            Self::Held => "Held",
            Self::Done => "Done",
            Self::Other => "Other",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphGroup<'a> {
    pub key: GroupKey,
    pub rows: Vec<&'a GraphNode>,
}

/// The list form: Ready first, in the order to start them, then Blocked, Held and Done, and the
/// rest (in review, needs you, stale, failed) under Other so no item is left out. A group with
/// no rows is not listed.
pub fn list_groups<'a>(g: &FeatureGraph, keep: &[&'a GraphNode]) -> Vec<GraphGroup<'a>> {
    let order: HashMap<&str, usize> = g
        .ready
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut rows: Vec<&GraphNode> = keep.to_vec();
    rows.sort_by(|a, b| {
        let oa = order.get(a.id.as_str()).copied().unwrap_or(usize::MAX);
        let ob = order.get(b.id.as_str()).copied().unwrap_or(usize::MAX);
        oa.cmp(&ob)
            .then(b.holds.cmp(&a.holds))
            .then(a.id.cmp(&b.id))
    });
    let group_of = |n: &GraphNode| match status_of(n) {
        GraphStatus::Ready => GroupKey::Ready,
        GraphStatus::Blocked => GroupKey::Blocked,
        GraphStatus::Held => GroupKey::Held,
        s if s.finished() => GroupKey::Done,
        _ => GroupKey::Other,
    };
    let mut groups: Vec<GraphGroup> = [
        GroupKey::Ready,
        GroupKey::Blocked,
        GroupKey::Held,
        GroupKey::Done,
        GroupKey::Other,
    ]
    .into_iter()
    .map(|key| GraphGroup {
        key,
        rows: Vec::new(),
    })
    .collect();
    for n in rows {
        let k = group_of(n);
        if let Some(grp) = groups.iter_mut().find(|x| x.key == k) {
            grp.rows.push(n);
        }
    }
    groups.retain(|x| !x.rows.is_empty());
    groups
}

/// What the list says for a ready row: where it stands in the order and what it holds back.
pub fn ready_text(g: &FeatureGraph, n: &GraphNode) -> String {
    let mut parts = Vec::new();
    if let Some(at) = g.ready.iter().position(|id| *id == n.id) {
        parts.push(format!("start {} of {}", at + 1, g.ready.len()));
    }
    if n.critical {
        parts.push("on the critical path".into());
    }
    if n.holds > 0 {
        parts.push(format!("holds back {}", n.holds));
    }
    parts.join(", ")
}

/// The ids the chain of node `id` covers, itself included: what a selection highlights.
pub fn chain_of(g: &FeatureGraph, id: &str) -> BTreeSet<String> {
    let Some(n) = g.nodes.iter().find(|x| x.id == id) else {
        return BTreeSet::new();
    };
    let mut out: BTreeSet<String> = n.chain.iter().flatten().cloned().collect();
    out.insert(id.to_string());
    out
}

/// The geometry, in pixels. Fixed, so a node does not move when its text changes.
pub mod geometry {
    pub const W: f64 = 200.0;
    pub const H: f64 = 52.0;
    pub const GAP_X: f64 = 64.0;
    pub const GAP_Y: f64 = 18.0;
    pub const PAD: f64 = 16.0;
}
use geometry::{GAP_X, GAP_Y, H, PAD, W};

pub fn cell_x(col: u32) -> f64 {
    PAD + f64::from(col) * (W + GAP_X)
}

pub fn cell_y(row: u32) -> f64 {
    PAD + f64::from(row) * (H + GAP_Y)
}

/// The size of the drawing for the cells shown.
pub fn extent(cells: &[(u32, u32)]) -> (f64, f64) {
    let cols = cells.iter().map(|c| c.0 + 1).max().unwrap_or(0);
    let rows = cells.iter().map(|c| c.1 + 1).max().unwrap_or(0);
    let (cols, rows) = (f64::from(cols), f64::from(rows));
    (
        PAD * 2.0 + cols * W + (cols - 1.0).max(0.0) * GAP_X,
        PAD * 2.0 + rows * H + (rows - 1.0).max(0.0) * GAP_Y,
    )
}

/// The path of a link from the right edge of the prerequisite to the left edge of the item that
/// waits.
pub fn edge_path(a: (u32, u32), b: (u32, u32)) -> String {
    let x1 = cell_x(a.0) + W;
    let y1 = cell_y(a.1) + H / 2.0;
    let x2 = cell_x(b.0);
    let y2 = cell_y(b.1) + H / 2.0;
    let bend = ((x2 - x1) / 2.0).max(24.0);
    format!("M{x1} {y1}C{} {y1} {} {y2} {x2} {y2}", x1 + bend, x2 - bend)
}

/// An arrow key in the drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

impl Arrow {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "ArrowLeft" => Some(Self::Left),
            "ArrowRight" => Some(Self::Right),
            "ArrowUp" => Some(Self::Up),
            "ArrowDown" => Some(Self::Down),
            _ => None,
        }
    }
}

/// The cell to move to from `id` with an arrow key: back along a link, on along one, or the next
/// row in the column.
pub fn neighbour(cells: &[Cell], edges: &[DrawnEdge], id: &str, key: Arrow) -> Option<String> {
    let at = cells.iter().find(|c| c.id == id)?;
    match key {
        Arrow::Left | Arrow::Right => {
            let ids: Vec<&str> = edges
                .iter()
                .filter_map(|e| match key {
                    Arrow::Left if e.to == id => Some(e.from.as_str()),
                    Arrow::Right if e.from == id => Some(e.to.as_str()),
                    _ => None,
                })
                .collect();
            cells
                .iter()
                .filter(|c| ids.contains(&c.id.as_str()))
                .min_by_key(|c| (c.row.abs_diff(at.row), c.row))
                .map(|c| c.id.clone())
        }
        Arrow::Up | Arrow::Down => {
            let mut same: Vec<&Cell> = cells.iter().filter(|c| c.col == at.col).collect();
            same.sort_by_key(|c| c.row);
            let i = same.iter().position(|c| c.id == id)?;
            let j = if key == Arrow::Down {
                i.checked_add(1)?
            } else {
                i.checked_sub(1)?
            };
            same.get(j).map(|c| c.id.clone())
        }
    }
}

/// The cells in the order Tab visits them: left to right, top to bottom.
pub fn tab_order(cells: &[Cell]) -> Vec<Cell> {
    let mut out = cells.to_vec();
    out.sort_by_key(|c| (c.col, c.row));
    out
}

/// The graph tab's parameters in the address.
pub const KEYS: [&str; 6] = ["tab", "gview", "status", "blocked", "critical", "node"];

/// The graph tab the address names: `tab=graph`, `gview=list`, `status=blocked`, `blocked=1`,
/// `critical=1`, `node=<id>`. Only a feature's page has one.
pub fn decode_graph(search: &str) -> GraphView {
    let q = parse_query(search);
    let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    if super::views::decode_feature(search).is_none() {
        return GraphView::default();
    }
    GraphView {
        tab: match get("tab") {
            Some("graph") => FeatureTab::Graph,
            Some("artifacts") => FeatureTab::Artifacts,
            Some("spec") => FeatureTab::Spec,
            _ => FeatureTab::Overview,
        },
        mode: if get("gview") == Some("list") {
            GraphMode::List
        } else {
            GraphMode::Graph
        },
        status: get("status").and_then(GraphStatus::from_key),
        blocked: get("blocked") == Some("1"),
        critical: get("critical") == Some("1"),
        node: get("node").filter(|n| !n.is_empty()).map(str::to_string),
    }
}

/// Drops the graph tab's parameters from `search`, keeping every other one.
pub fn without_graph(search: &str) -> String {
    let mut q = parse_query(search);
    q.retain(|(k, _)| !KEYS.contains(&k.as_str()));
    write_query(&q)
}

/// Writes the graph tab into `search`, keeping every other parameter. Only the open spec, graph
/// or artifacts tab of a feature names itself.
pub fn encode_graph(search: &str, v: &GraphView, feature: Option<&str>) -> String {
    let mut q = parse_query(&without_graph(search));
    let mut set = |k: &str, val: &str| q.push((k.into(), val.into()));
    if feature.is_some() {
        match v.tab {
            FeatureTab::Artifacts => set("tab", "artifacts"),
            FeatureTab::Spec => set("tab", "spec"),
            FeatureTab::Graph => {
                set("tab", "graph");
                if v.mode == GraphMode::List {
                    set("gview", "list");
                }
                if let Some(s) = v.status {
                    set("status", s.key());
                }
                if v.blocked {
                    set("blocked", "1");
                }
                if v.critical {
                    set("critical", "1");
                }
                if let Some(n) = &v.node {
                    set("node", n);
                }
            }
            FeatureTab::Overview => {}
        }
    }
    write_query(&q)
}

/// The summary line over the graph: how many items, what is ready, the critical path and any
/// cycle.
pub fn summary(g: &FeatureGraph, v: &GraphView, kept: usize) -> String {
    let open = g
        .nodes
        .iter()
        .filter(|n| !matches!(n.stage.as_deref(), Some("done" | "closed")))
        .count();
    let mut s = format!(
        "{}, {open} not finished, {} ready",
        plural(g.nodes.len(), "item"),
        g.ready.len()
    );
    if g.critical.is_empty() {
        s.push_str(", nothing waits on anything open");
    } else {
        s.push_str(&format!(
            ", critical path {} long: {}",
            g.critical.len(),
            g.critical.join(" then ")
        ));
    }
    let f = filter_text(v);
    if !f.is_empty() {
        s.push_str(&format!(". Showing {kept} ({f})"));
    }
    if !g.cyclic.is_empty() {
        s.push_str(&format!(
            ". {} on a dependency cycle ({}) sit in the first column",
            plural(g.cyclic.len(), "item"),
            g.cyclic.join(", ")
        ));
    }
    if !g.behind_cycle.is_empty() {
        let verb = if g.behind_cycle.len() == 1 {
            "waits"
        } else {
            "wait"
        };
        s.push_str(&format!(
            ", and {} only {verb} on it",
            g.behind_cycle.join(", ")
        ));
    }
    s.push('.');
    s
}

/// `n` and a noun, made plural past one.
pub fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// `s` cut to `max` characters, with an ellipsis when it was longer.
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

/// The zoom steps the buttons and keys move through.
pub const ZOOMS: [f64; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// The next zoom step from `zoom` in direction `dir` (1 in, -1 out).
pub fn zoom_step(zoom: f64, dir: i32) -> f64 {
    let at = ZOOMS
        .iter()
        .position(|z| *z >= zoom - 1e-6)
        .unwrap_or(ZOOMS.len() - 1) as i32;
    ZOOMS[(at + dir).clamp(0, ZOOMS.len() as i32 - 1) as usize]
}

/// The zoom that fits a drawing of `size` into a box of `room`, never past 100%.
pub fn fit_zoom(size: (f64, f64), room: (f64, f64)) -> Option<f64> {
    if size.0 <= 0.0 || size.1 <= 0.0 {
        return None;
    }
    let z = 1f64.min(room.0 / size.0).min(room.1 / size.1);
    // A hidden or unmeasured box has no size; leave the zoom alone then.
    (z > 0.0).then(|| ((z * 100.0).floor() / 100.0).max(0.1))
}

/// The statuses a node or a folded cell gives its box, as classes.
pub fn cell_classes(c: &Cell, v: &GraphView, chain: &BTreeSet<String>) -> String {
    let Some(n) = &c.node else {
        return "gnode folded dim".into();
    };
    let dim = chain.len() > 1;
    let st = status_of(n);
    let mut out = vec![
        "gnode".to_string(),
        format!("s-{}", st.key().replace('_', "-")),
    ];
    let mut add = |on: bool, class: &str| {
        if on {
            out.push(class.into());
        }
    };
    add(n.critical, "critical");
    add(n.holds > 0, "holder");
    add(n.cycle, "cycle");
    add(n.behind_cycle, "behind-cycle");
    add(v.node.as_deref() == Some(n.id.as_str()), "selected");
    add(chain.contains(&n.id), "in-chain");
    add(dim && !chain.contains(&n.id), "dim");
    out.join(" ")
}

/// The classes of a drawn link: held or resolved, derived, and its place in the selected chain.
pub fn edge_classes(e: &DrawnEdge, chain: &BTreeSet<String>) -> String {
    let dim = chain.len() > 1;
    let in_chain = chain.contains(&e.from) && chain.contains(&e.to);
    let mut out = vec!["edge", if e.held { "held" } else { "resolved" }];
    if e.kind == EdgeKind::Derived {
        out.push("derived");
    }
    if dim {
        out.push(if in_chain { "in-chain" } else { "dim" });
    }
    out.join(" ")
}

/// A link's tooltip.
pub fn edge_title(e: &DrawnEdge) -> String {
    let mut s = format!("{} must finish before {}", e.from, e.to);
    if !e.held {
        s.push_str(" (done)");
    }
    if e.kind == EdgeKind::Derived
        && let Some(r) = &e.reason
    {
        s.push_str(&format!(" (derived: {r})"));
    }
    s
}

/// A box's two lines: the glyph, id, status and what it holds; then the title.
pub fn cell_lines(c: &Cell) -> (String, String) {
    match &c.node {
        Some(n) => {
            let st = status_of(n);
            let word = if n.cycle { "cycle" } else { st.label() };
            let holds = if n.holds > 0 {
                format!(" · holds {}", n.holds)
            } else {
                String::new()
            };
            // A long id is cut in the box; the tooltip and the label name it whole.
            (
                format!("{} {} · {word}{holds}", st.glyph(), clip(&n.id, 14)),
                clip(&n.title, 30),
            )
        }
        None => (
            format!("✓ {}", plural(c.folded.len(), "finished item")),
            "Press Enter to show".into(),
        ),
    }
}

/// What a screen reader hears for a box.
pub fn cell_label(c: &Cell) -> String {
    match &c.node {
        Some(n) => node_label(n),
        None => format!(
            "{}, folded. Press Enter to show them.",
            plural(c.folded.len(), "finished item")
        ),
    }
}

/// How many of the page's items each feature tab shows in its label.
pub fn graph_tab_label(items: usize) -> String {
    if items > 0 {
        format!("Dependency graph ({items})")
    } else {
        "Dependency graph".into()
    }
}

/// Nodes by id, for the drawing's lookups.
pub fn by_id(cells: &[Cell]) -> BTreeMap<&str, &Cell> {
    cells.iter().map(|c| (c.id.as_str(), c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str) -> GraphNode {
        GraphNode {
            id: id.into(),
            title: id.into(),
            stage: Some("ready".into()),
            ..GraphNode::default()
        }
    }

    fn with(id: &str, f: impl FnOnce(&mut GraphNode)) -> GraphNode {
        let mut n = node(id);
        f(&mut n);
        n
    }

    fn graph(nodes: Vec<GraphNode>, edges: &[(&str, &str)], ready: &[&str]) -> FeatureGraph {
        FeatureGraph {
            id: "f1".into(),
            ready: ready.iter().map(|s| s.to_string()).collect(),
            nodes,
            edges: edges
                .iter()
                .map(|(a, b)| GraphEdge {
                    from: a.to_string(),
                    to: b.to_string(),
                    held: true,
                    ..GraphEdge::default()
                })
                .collect(),
            ..FeatureGraph::default()
        }
    }

    fn all(g: &FeatureGraph) -> Vec<&GraphNode> {
        g.nodes.iter().collect()
    }

    #[test]
    fn a_status_a_failed_check_and_a_stale_item_are_told_apart() {
        let st = |f: fn(&mut GraphNode)| status_of(&with("a", f));
        assert_eq!(
            st(|n| {
                n.stage = Some("needs_you".into());
                n.needs = Some("check_failed".into());
            }),
            GraphStatus::Failed
        );
        assert_eq!(st(|n| n.stale = true), GraphStatus::Stale);
        assert_eq!(
            st(|n| {
                n.stage = Some("done".into());
                n.stale = true;
            }),
            GraphStatus::Done
        );
        assert_eq!(
            st(|n| {
                n.stage = Some("needs_you".into());
                n.needs = Some("question".into());
            }),
            GraphStatus::NeedsYou
        );
        assert_eq!(
            st(|n| n.stage = Some("from_a_newer_build".into())),
            GraphStatus::Triage
        );
    }

    #[test]
    fn the_filters_keep_what_matches_all_of_them_and_say_so() {
        let g = graph(
            vec![
                with("a", |n| {
                    n.stage = Some("blocked".into());
                    n.critical = true;
                }),
                with("b", |n| n.stage = Some("blocked".into())),
                with("c", |n| n.stage = Some("done".into())),
            ],
            &[],
            &[],
        );
        let ids = |v: GraphView| {
            shown(&g, &v)
                .iter()
                .map(|n| n.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(GraphView {
                status: Some(GraphStatus::Blocked),
                ..GraphView::default()
            }),
            ["a", "b"]
        );
        assert_eq!(
            ids(GraphView {
                blocked: true,
                critical: true,
                ..GraphView::default()
            }),
            ["a"]
        );
        assert_eq!(statuses_in(&g), [GraphStatus::Blocked, GraphStatus::Done]);
        let v = GraphView {
            status: Some(GraphStatus::Blocked),
            critical: true,
            ..GraphView::default()
        };
        assert_eq!(filter_text(&v), "status blocked, critical path only");
        assert_eq!(filter_text(&GraphView::default()), "");
    }

    #[test]
    fn the_list_groups_ready_in_start_order_and_drops_no_item() {
        let g = graph(
            vec![
                node("a"),
                with("b", |n| n.holds = 2),
                with("c", |n| {
                    n.stage = Some("blocked".into());
                    n.waits = vec!["b".into()];
                }),
                with("d", |n| {
                    n.stage = Some("held".into());
                    n.holder = Some("w1".into());
                }),
                with("e", |n| n.stage = Some("done".into())),
                with("f", |n| n.stage = Some("in_review".into())),
                with("g", |n| n.stage = Some("closed".into())),
            ],
            &[("b", "c")],
            &["b", "a"],
        );
        let groups = list_groups(&g, &all(&g));
        let got: Vec<(&str, Vec<&str>)> = groups
            .iter()
            .map(|x| (x.key.key(), x.rows.iter().map(|r| r.id.as_str()).collect()))
            .collect();
        assert_eq!(
            got,
            [
                ("ready", vec!["b", "a"]),
                ("blocked", vec!["c"]),
                ("held", vec!["d"]),
                ("done", vec!["e", "g"]),
                ("other", vec!["f"]),
            ]
        );
        let blocked = shown(
            &g,
            &GraphView {
                blocked: true,
                ..GraphView::default()
            },
        );
        let keys: Vec<_> = list_groups(&g, &blocked).iter().map(|x| x.key).collect();
        assert_eq!(keys, [GroupKey::Blocked]);
        assert_eq!(ready_text(&g, &g.nodes[1]), "start 1 of 2, holds back 2");
    }

    #[test]
    fn a_wait_and_a_node_read_as_one_sentence() {
        let n = with("t3", |n| {
            n.stage = Some("blocked".into());
            n.waits = vec!["t2".into()];
            n.holds = 1;
            n.critical = true;
            n.title = "Write tests".into();
        });
        assert_eq!(wait_text(&n), "waits for t2 (depends on)");
        assert_eq!(
            node_label(&n),
            "t3: Write tests, Blocked, waits for t2 (depends on), holds back 1, on the critical path"
        );
        assert_eq!(wait_text(&node("x")), "");
        let x = with("x", |n| {
            n.cycle = true;
            n.waits = vec!["y".into()];
        });
        let w = with("w", |n| {
            n.behind_cycle = true;
            n.waits = vec!["y".into()];
        });
        assert!(wait_text(&x).contains("is on a dependency cycle"));
        assert!(wait_text(&w).contains("waits on a dependency cycle"));
        let out = with("t6", |n| n.outside = Some(vec!["u1".into()]));
        assert_eq!(wait_text(&out), "waits for u1, under another feature");
        let d = with("t2", |n| {
            n.waits = vec!["t1".into()];
            n.waits_derived = vec![DerivedWait {
                item: "t1".into(),
                reason: "t1 changes api/a.yaml, which t2 reads".into(),
            }];
        });
        assert_eq!(
            wait_text(&d),
            "waits for t1 (derived: t1 changes api/a.yaml, which t2 reads)"
        );
    }

    #[test]
    fn the_chain_behind_an_item_is_what_must_finish_first() {
        let g = graph(
            vec![
                node("a"),
                with("b", |n| n.chain = Some(vec!["a".into()])),
                with("c", |n| n.chain = Some(vec!["a".into(), "b".into()])),
            ],
            &[],
            &[],
        );
        assert_eq!(
            chain_of(&g, "c").into_iter().collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(chain_of(&g, "a").len(), 1);
        assert!(chain_of(&g, "zzz").is_empty());
    }

    #[test]
    fn past_the_limit_finished_work_folds_per_run_and_opening_one_shows_it() {
        let nodes: Vec<GraphNode> = (0..MAX_DRAWN + 10)
            .map(|i| {
                with(&format!("n{i}"), |n| {
                    n.stage = Some(if i < 12 { "done" } else { "ready" }.into());
                    n.col = (i % 7) as u32;
                    n.row = (i / 7) as u32;
                })
            })
            .collect();
        // n0 to n5 are one run of finished work; n6 and n7 another; the rest stand alone.
        let edges = [
            ("n0", "n1"),
            ("n1", "n2"),
            ("n2", "n3"),
            ("n3", "n4"),
            ("n4", "n5"),
            ("n6", "n7"),
            ("n5", "n20"),
        ];
        let g = graph(nodes.clone(), &edges, &[]);
        let d = drawn(&g, &all(&g), &BTreeSet::new());
        let mut sizes: Vec<usize> = d
            .nodes
            .iter()
            .filter(|c| c.node.is_none())
            .map(|c| c.folded.len())
            .collect();
        sizes.sort();
        assert_eq!(sizes, [1, 1, 1, 1, 2, 6]);
        assert!(d.nodes.len() < nodes.len() - 5);
        assert!(
            d.edges
                .iter()
                .any(|e| e.from.starts_with(FOLDED) && e.to == "n20")
        );
        assert!(d.edges.iter().all(|e| e.from != e.to));
        let open = drawn(&g, &all(&g), &BTreeSet::from(["n3".to_string()]));
        assert!(open.nodes.iter().any(|c| c.id == "n0"));
        assert!(!open.nodes.iter().any(|c| c.folded.contains(&"n0".into())));
        let few = graph(nodes[..10].to_vec(), &[], &[]);
        assert!(
            drawn(&few, &all(&few), &BTreeSet::new())
                .nodes
                .iter()
                .all(|c| c.node.is_some())
        );
    }

    #[test]
    fn arrow_keys_follow_a_link_or_step_within_a_column() {
        let g = graph(
            vec![
                node("a"),
                with("b", |n| n.col = 1),
                with("c", |n| {
                    n.col = 1;
                    n.row = 1;
                }),
            ],
            &[("a", "b"), ("a", "c")],
            &[],
        );
        let d = drawn(&g, &all(&g), &BTreeSet::new());
        let go = |id, k| neighbour(&d.nodes, &d.edges, id, k);
        assert_eq!(go("a", Arrow::Right).as_deref(), Some("b"));
        assert_eq!(go("c", Arrow::Left).as_deref(), Some("a"));
        assert_eq!(go("b", Arrow::Down).as_deref(), Some("c"));
        assert_eq!(go("b", Arrow::Up), None);
        assert_eq!(go("a", Arrow::Left), None);
        let order: Vec<String> = tab_order(&d.nodes).into_iter().map(|c| c.id).collect();
        assert_eq!(order, ["a", "b", "c"]);
    }

    #[test]
    fn the_drawing_is_sized_to_its_cells_and_a_link_runs_right_to_left() {
        assert_eq!(extent(&[]), (32.0, 32.0));
        let e = extent(&[(2, 1)]);
        assert!(e.0 > extent(&[(1, 1)]).0 && e.1 > extent(&[(2, 0)]).1);
        assert_eq!(edge_path((0, 0), (1, 0)), "M216 42C248 42 248 42 280 42");
        assert_eq!(zoom_step(1.0, 1), 1.25);
        assert_eq!(zoom_step(0.25, -1), 0.25);
        assert_eq!(zoom_step(0.6, -1), 0.5);
        assert_eq!(fit_zoom((2000.0, 400.0), (1000.0, 800.0)), Some(0.5));
        assert_eq!(fit_zoom((0.0, 0.0), (1.0, 1.0)), None);
    }

    #[test]
    fn the_graph_tab_is_in_the_address_and_nowhere_else() {
        let v = GraphView {
            tab: FeatureTab::Graph,
            mode: GraphMode::List,
            status: Some(GraphStatus::Blocked),
            blocked: true,
            critical: true,
            node: Some("t3".into()),
        };
        let search = encode_graph("room=r&view=features&feature=f1", &v, Some("f1"));
        assert_eq!(
            search,
            "room=r&view=features&feature=f1&tab=graph&gview=list&status=blocked&blocked=1&critical=1&node=t3"
        );
        assert_eq!(decode_graph(&search), v);
        assert_eq!(
            decode_graph("?view=features&feature=f1&tab=graph"),
            GraphView {
                tab: FeatureTab::Graph,
                ..GraphView::default()
            }
        );
        assert_eq!(
            decode_graph("?tab=graph&status=blocked"),
            GraphView::default(),
            "no feature, no graph tab"
        );
        assert_eq!(
            decode_graph("?feature=f1&tab=graph&status=nonsense&node="),
            GraphView {
                tab: FeatureTab::Graph,
                ..GraphView::default()
            },
            "an unknown status is dropped"
        );
        assert_eq!(encode_graph("a=1&tab=graph", &v, None), "a=1");
        assert_eq!(
            encode_graph("feature=f1", &GraphView::default(), Some("f1")),
            "feature=f1"
        );
        let spec = GraphView {
            tab: FeatureTab::Spec,
            ..GraphView::default()
        };
        assert_eq!(
            encode_graph("feature=f1", &spec, Some("f1")),
            "feature=f1&tab=spec"
        );
        assert_eq!(decode_graph("?feature=f1&tab=spec"), spec);
    }

    #[test]
    fn a_title_from_the_log_is_plain_text_and_null_is_no_graph() {
        assert_eq!(parse_graph("null"), None);
        assert_eq!(parse_graph("not json"), None);
        let g = parse_graph(
            r#"{"id":"f1","nodes":[{"id":"t7","title":"evil\u202etitle","stage":"ready","col":0,"row":0}],"edges":[{"from":"t7","to":"t8","kind":"derived","reason":"x\u202ey","held":true}]}"#,
        )
        .unwrap();
        assert_eq!(g.nodes[0].title, "eviltitle");
        assert_eq!(g.edges[0].reason.as_deref(), Some("xy"));
        assert_eq!(g.edges[0].kind, EdgeKind::Derived);
    }

    #[test]
    fn a_box_reads_its_status_and_a_selection_dims_what_is_not_behind_it() {
        let g = graph(
            vec![
                with("a", |n| n.holds = 1),
                with("b", |n| {
                    n.stage = Some("blocked".into());
                    n.chain = Some(vec!["a".into()]);
                    n.critical = true;
                }),
                node("c"),
            ],
            &[("a", "b")],
            &[],
        );
        let d = drawn(&g, &all(&g), &BTreeSet::new());
        let v = GraphView {
            node: Some("b".into()),
            ..GraphView::default()
        };
        let chain = chain_of(&g, "b");
        assert_eq!(
            cell_classes(&d.nodes[1], &v, &chain),
            "gnode s-blocked critical selected in-chain"
        );
        assert_eq!(cell_classes(&d.nodes[2], &v, &chain), "gnode s-ready dim");
        assert_eq!(edge_classes(&d.edges[0], &chain), "edge held in-chain");
        assert_eq!(
            cell_lines(&d.nodes[0]),
            ("● a · Ready · holds 1".into(), "a".into())
        );
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(edge_title(&d.edges[0]), "a must finish before b");
    }
}
