//! The work map: every open item on one graph, in lanes by feature and repo, with the waits,
//! splits, shared files and relations between them. kbl-core lays it out (wasm
//! `work_map_json`); this module reads it, filters it, packs the rows of what is shown and says
//! it in words. The address keeps the form, the filters and the selected item.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::feature_graph::{GraphStatus, clip, geometry, plural};
use super::views::{parse_query, write_query};

/// What a lane groups.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Feature,
    Repo,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Lane {
    pub key: String,
    #[serde(default)]
    pub kind: LaneKind,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub feature: Option<String>,
    #[serde(default)]
    pub items: usize,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MapNode {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub holder: Option<String>,
    #[serde(default)]
    pub needs: Option<String>,
    #[serde(default)]
    pub lane: u32,
    #[serde(default)]
    pub col: u32,
    #[serde(default)]
    pub row: u32,
    #[serde(default)]
    pub holds: u32,
    /// Finished, shown because an open item still waits on its release.
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub cycle: bool,
    /// The repo its work lands in, for the architecture map.
    #[serde(default)]
    pub repo: Option<String>,
}

/// What a link says.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    #[default]
    Waits,
    Split,
    Shares,
    Related,
}

/// Every kind, in the order the bar lists them.
pub const KINDS: [LinkKind; 4] = [
    LinkKind::Waits,
    LinkKind::Split,
    LinkKind::Shares,
    LinkKind::Related,
];

impl LinkKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Waits => "waits",
            Self::Split => "split",
            Self::Shares => "shares",
            Self::Related => "related",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.key() == s)
    }

    /// The bar's word for the kind.
    pub fn label(self) -> &'static str {
        match self {
            Self::Waits => "Waits",
            Self::Split => "Splits",
            Self::Shares => "Shared files",
            Self::Related => "Related",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MapLink {
    #[serde(default)]
    pub kind: LinkKind,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub held: bool,
    #[serde(default)]
    pub derived: bool,
    #[serde(default)]
    pub release: bool,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct WorkMap {
    #[serde(default)]
    pub lanes: Vec<Lane>,
    #[serde(default)]
    pub nodes: Vec<MapNode>,
    #[serde(default)]
    pub links: Vec<MapLink>,
    #[serde(default)]
    pub omitted: usize,
}

pub fn parse_map(json: &str) -> Option<WorkMap> {
    serde_json::from_str(json).ok()
}

/// A node's status, in the words and shapes the feature graph uses.
pub fn status_of(n: &MapNode) -> GraphStatus {
    if n.closed {
        return GraphStatus::Done;
    }
    if n.needs.as_deref() == Some("check_failed") {
        return GraphStatus::Failed;
    }
    n.stage
        .as_deref()
        .and_then(GraphStatus::from_key)
        .unwrap_or(GraphStatus::Triage)
}

/// Which items the map shows besides the lane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    All,
    /// Held back by a link.
    Blocked,
    /// Waiting on a person.
    NeedsYou,
    /// An agent holds it or it is in review.
    Moving,
}

pub const FOCI: [Focus; 4] = [Focus::All, Focus::Blocked, Focus::NeedsYou, Focus::Moving];

impl Focus {
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Blocked => "blocked",
            Self::NeedsYou => "needs",
            Self::Moving => "moving",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Everything open",
            Self::Blocked => "Blocked",
            Self::NeedsYou => "Needs you",
            Self::Moving => "In progress",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        FOCI.into_iter().find(|f| f.key() == s)
    }
}

/// The map drawn, the same items as rows, or the one that suits the window: drawn on a wide
/// one and listed on a phone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapMode {
    #[default]
    Auto,
    Graph,
    List,
}

/// What the page keeps of the map. All of it is in the address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapView {
    pub mode: MapMode,
    /// The lane's key, or None for every lane.
    pub lane: Option<String>,
    pub focus: Focus,
    /// Kinds of link not drawn.
    pub hidden: BTreeSet<LinkKind>,
    /// The selected item.
    pub node: Option<String>,
}

impl MapView {
    pub fn filtered(&self) -> bool {
        self.lane.is_some() || self.focus != Focus::All
    }
}

/// The map's parameters in the address.
pub const KEYS: [&str; 5] = ["mview", "mlane", "mshow", "mhide", "mnode"];

/// The map the address names: `mview=graph|list`, `mlane=<lane key>`, `mshow=blocked|needs|moving`,
/// `mhide=split,related`, `mnode=<id>`. Only the map view has one.
pub fn decode_map(search: &str) -> MapView {
    let q = parse_query(search);
    let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
    if get("view") != Some("map") {
        return MapView::default();
    }
    MapView {
        mode: match get("mview") {
            Some("graph") => MapMode::Graph,
            Some("list") => MapMode::List,
            _ => MapMode::Auto,
        },
        lane: get("mlane").filter(|l| !l.is_empty()).map(str::to_string),
        focus: get("mshow").and_then(Focus::from_key).unwrap_or_default(),
        hidden: get("mhide")
            .map(|h| h.split(',').filter_map(LinkKind::from_key).collect())
            .unwrap_or_default(),
        node: get("mnode").filter(|n| !n.is_empty()).map(str::to_string),
    }
}

/// Drops the map's parameters from `search`, keeping every other one.
pub fn without_map(search: &str) -> String {
    let mut q = parse_query(search);
    q.retain(|(k, _)| !KEYS.contains(&k.as_str()));
    write_query(&q)
}

/// Writes the map into `search`, keeping every other parameter. Defaults are left out.
pub fn encode_map(search: &str, v: &MapView) -> String {
    let mut q = parse_query(&without_map(search));
    let mut set = |k: &str, val: &str| q.push((k.into(), val.into()));
    match v.mode {
        MapMode::Graph => set("mview", "graph"),
        MapMode::List => set("mview", "list"),
        MapMode::Auto => {}
    }
    if let Some(l) = &v.lane {
        set("mlane", l);
    }
    if v.focus != Focus::All {
        set("mshow", v.focus.key());
    }
    if !v.hidden.is_empty() {
        let h: Vec<&str> = v.hidden.iter().map(|k| k.key()).collect();
        set("mhide", &h.join(","));
    }
    if let Some(n) = &v.node {
        set("mnode", n);
    }
    write_query(&q)
}

/// Whether the focus keeps a node.
fn focus_keeps(f: Focus, n: &MapNode) -> bool {
    let st = status_of(n);
    match f {
        Focus::All => true,
        Focus::Blocked => st == GraphStatus::Blocked,
        Focus::NeedsYou => matches!(st, GraphStatus::NeedsYou | GraphStatus::Failed),
        Focus::Moving => matches!(st, GraphStatus::Held | GraphStatus::InReview),
    }
}

/// The nodes the filters keep, in the fold's order. `scope` limits them to the items of the
/// project the page shows, when it shows one.
pub fn shown<'a>(
    m: &'a WorkMap,
    v: &MapView,
    scope: Option<&BTreeSet<String>>,
) -> Vec<&'a MapNode> {
    let lane = v
        .lane
        .as_deref()
        .and_then(|l| m.lanes.iter().position(|x| x.key == l));
    m.nodes
        .iter()
        .filter(|n| lane.is_none_or(|l| n.lane as usize == l))
        .filter(|n| focus_keeps(v.focus, n))
        .filter(|n| scope.is_none_or(|s| s.contains(&n.id)))
        .collect()
}

pub mod size {
    /// The gutter left of the first column that holds each lane's name.
    pub const GUTTER: f64 = 184.0;
    /// The space between two lanes.
    pub const LANE_GAP: f64 = 28.0;
}
use geometry::{GAP_X, GAP_Y, H, PAD, W};
use size::{GUTTER, LANE_GAP};

/// A node where it is drawn: its column and row among what is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub col: u32,
    pub row: u32,
    /// The index of its lane among the lanes drawn.
    pub band: u32,
    pub node: MapNode,
    /// For one box that stands for a lane's items with no link, how many it holds. Its node
    /// carries the lane's key as its id.
    pub folded: usize,
}

/// Fewest items with no link that a lane folds into one box until it is opened.
pub const FOLD_FROM: usize = 3;

/// A lane as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub lane: Lane,
    pub top: u32,
    pub rows: u32,
    pub shown: usize,
}

/// What is drawn: cells packed again for what the filters kept, with empty columns dropped and
/// each lane as deep as its fullest column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub cells: Vec<Cell>,
    pub bands: Vec<Band>,
    pub links: Vec<MapLink>,
    pub columns: u32,
    pub rows: u32,
}

/// `opened` are the keys of lanes whose items with no link are shown one by one; in any other
/// lane, [`FOLD_FROM`] or more of them fold into one box in the first column, so the links
/// stay in view.
pub fn drawn(
    m: &WorkMap,
    keep: &[&MapNode],
    hidden: &BTreeSet<LinkKind>,
    opened: &BTreeSet<String>,
) -> Drawn {
    let linked: BTreeSet<&str> = m
        .links
        .iter()
        .flat_map(|l| [l.from.as_str(), l.to.as_str()])
        .collect();
    let mut lone: BTreeMap<u32, Vec<&MapNode>> = BTreeMap::new();
    for n in keep.iter().filter(|n| !linked.contains(n.id.as_str())) {
        lone.entry(n.lane).or_default().push(n);
    }
    lone.retain(|lane, nodes| {
        let key = m.lanes.get(*lane as usize).map(|l| l.key.as_str());
        nodes.len() >= FOLD_FROM && !key.is_some_and(|k| opened.contains(k))
    });
    let folded: BTreeSet<&str> = lone.values().flatten().map(|n| n.id.as_str()).collect();
    let mut fold_nodes: Vec<MapNode> = lone
        .iter()
        .map(|(lane, nodes)| MapNode {
            id: m
                .lanes
                .get(*lane as usize)
                .map(|l| l.key.clone())
                .unwrap_or_default(),
            title: format!("{} with no link", plural(nodes.len(), "item")),
            lane: *lane,
            col: 0,
            row: u32::MAX,
            ..MapNode::default()
        })
        .collect();
    let fold_size: BTreeMap<u32, usize> = lone.iter().map(|(l, n)| (*l, n.len())).collect();
    let mut all: Vec<&MapNode> = keep
        .iter()
        .copied()
        .filter(|n| !folded.contains(n.id.as_str()))
        .collect();
    let first_col = keep.iter().map(|n| n.col).min().unwrap_or(0);
    for f in &mut fold_nodes {
        f.col = first_col;
    }
    all.extend(fold_nodes.iter());
    let keep = &all[..];
    let cols: BTreeSet<u32> = keep.iter().map(|n| n.col).collect();
    let col_at: BTreeMap<u32, u32> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i as u32))
        .collect();
    let lanes: BTreeSet<u32> = keep.iter().map(|n| n.lane).collect();
    let band_at: BTreeMap<u32, u32> = lanes
        .iter()
        .enumerate()
        .map(|(i, l)| (*l, i as u32))
        .collect();
    let mut by: BTreeMap<(u32, u32), Vec<&MapNode>> = BTreeMap::new();
    for n in keep {
        by.entry((band_at[&n.lane], col_at[&n.col]))
            .or_default()
            .push(n);
    }
    let mut depth = vec![1u32; lanes.len()];
    for ((band, _), nodes) in &mut by {
        nodes.sort_by_key(|n| n.row);
        depth[*band as usize] = depth[*band as usize].max(nodes.len() as u32);
    }
    let mut tops = Vec::with_capacity(depth.len());
    let mut at = 0;
    for d in &depth {
        tops.push(at);
        at += d;
    }
    let mut cells = Vec::with_capacity(keep.len());
    let mut counts = vec![0usize; lanes.len()];
    for ((band, col), nodes) in &by {
        for (i, n) in nodes.iter().enumerate() {
            counts[*band as usize] += if n.row == u32::MAX {
                fold_size.get(&n.lane).copied().unwrap_or(0)
            } else {
                1
            };
            let fold = (n.row == u32::MAX)
                .then(|| fold_size.get(&n.lane).copied())
                .flatten()
                .unwrap_or(0);
            cells.push(Cell {
                col: *col,
                row: tops[*band as usize] + i as u32,
                band: *band,
                node: (*n).clone(),
                folded: fold,
            });
        }
    }
    let bands = lanes
        .iter()
        .enumerate()
        .map(|(i, l)| Band {
            lane: m.lanes.get(*l as usize).cloned().unwrap_or_default(),
            top: tops[i],
            rows: depth[i],
            shown: counts[i],
        })
        .collect();
    let ids: BTreeSet<&str> = keep.iter().map(|n| n.id.as_str()).collect();
    let links = m
        .links
        .iter()
        .filter(|l| !hidden.contains(&l.kind))
        .filter(|l| ids.contains(l.from.as_str()) && ids.contains(l.to.as_str()))
        .cloned()
        .collect();
    Drawn {
        cells,
        bands,
        links,
        columns: cols.len() as u32,
        rows: at,
    }
}

pub fn cell_x(col: u32) -> f64 {
    GUTTER + PAD + f64::from(col) * (W + GAP_X)
}

pub fn cell_y(row: u32, band: u32) -> f64 {
    PAD + f64::from(row) * (H + GAP_Y) + f64::from(band) * LANE_GAP
}

/// The top of a band and its height, around its rows.
pub fn band_box(b: &Band, index: u32) -> (f64, f64) {
    let top = cell_y(b.top, index) - LANE_GAP / 2.0;
    let height = f64::from(b.rows) * (H + GAP_Y) - GAP_Y + LANE_GAP;
    (top.max(0.0), height)
}

/// The size of the drawing.
pub fn extent(d: &Drawn) -> (f64, f64) {
    let cols = f64::from(d.columns.max(1));
    let bands = d.bands.len().max(1) as u32;
    (
        GUTTER + PAD * 2.0 + cols * W + (cols - 1.0) * GAP_X,
        cell_y(d.rows.max(1), bands - 1) - GAP_Y + PAD,
    )
}

/// The path of a link: from the right edge of `a` to the left edge of `b` when `b` is further
/// right; otherwise out of the right edges of both, around the side.
pub fn link_path(a: &Cell, b: &Cell) -> String {
    let ay = cell_y(a.row, a.band) + H / 2.0;
    let by = cell_y(b.row, b.band) + H / 2.0;
    if b.col > a.col {
        let x1 = cell_x(a.col) + W;
        let x2 = cell_x(b.col);
        let bend = ((x2 - x1) / 2.0).max(24.0);
        format!("M{x1} {ay}C{} {ay} {} {by} {x2} {by}", x1 + bend, x2 - bend)
    } else {
        let x1 = cell_x(a.col) + W;
        let x2 = cell_x(b.col) + W;
        let out = GAP_X * 0.6 + f64::from(a.col.abs_diff(b.col)) * 8.0;
        format!("M{x1} {ay}C{} {ay} {} {by} {x2} {by}", x1 + out, x2 + out)
    }
}

/// The items around `id`: what it waits on and what waits on it, as far as the waits go, and
/// whatever any other link joins to it directly.
pub fn around(m: &WorkMap, id: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::from([id.to_string()]);
    for dir in [true, false] {
        let mut stack = vec![id.to_string()];
        while let Some(x) = stack.pop() {
            for l in m.links.iter().filter(|l| l.kind == LinkKind::Waits) {
                let (here, there) = if dir {
                    (&l.to, &l.from)
                } else {
                    (&l.from, &l.to)
                };
                if *here == x && out.insert(there.clone()) {
                    stack.push(there.clone());
                }
            }
        }
    }
    for l in m.links.iter().filter(|l| l.kind != LinkKind::Waits) {
        if l.from == id {
            out.insert(l.to.clone());
        } else if l.to == id {
            out.insert(l.from.clone());
        }
    }
    out
}

/// A box's classes: its status, what it holds, and its place around the selection.
pub fn cell_classes(n: &MapNode, v: &MapView, near: &BTreeSet<String>) -> String {
    let st = status_of(n);
    let mut out = vec![
        "gnode".to_string(),
        format!("s-{}", st.key().replace('_', "-")),
    ];
    let dim = near.len() > 1;
    let mut add = |on: bool, class: &str| {
        if on {
            out.push(class.into());
        }
    };
    add(n.holds > 0, "holder");
    add(n.cycle, "cycle");
    add(v.node.as_deref() == Some(n.id.as_str()), "selected");
    add(near.contains(&n.id), "in-chain");
    add(dim && !near.contains(&n.id), "dim");
    out.join(" ")
}

/// A link's classes: its kind, held or not, derived, and its place around the selection.
pub fn link_classes(l: &MapLink, near: &BTreeSet<String>) -> String {
    let mut out = vec!["edge".to_string(), format!("k-{}", l.kind.key())];
    if l.kind == LinkKind::Waits {
        out.push(if l.held { "held" } else { "resolved" }.into());
        if l.derived {
            out.push("derived".into());
        }
    }
    if near.len() > 1 {
        let on = near.contains(&l.from) && near.contains(&l.to);
        out.push(if on { "in-chain" } else { "dim" }.into());
    }
    out.join(" ")
}

/// A link in words, for its tooltip and the detail line.
pub fn link_text(l: &MapLink) -> String {
    match l.kind {
        LinkKind::Waits => {
            let mut s = format!("{} waits for {}", l.to, l.from);
            if l.release {
                s.push_str("'s release");
            }
            if !l.held {
                s.push_str(" (done)");
            }
            if l.derived {
                s.push_str(" (derived from the feature's docs)");
            }
            s
        }
        LinkKind::Split => format!("{} was split into {}", l.from, l.to),
        LinkKind::Shares => format!(
            "{} and {} both change {}; {} goes first",
            l.from,
            l.to,
            files_text(&l.files),
            l.from
        ),
        LinkKind::Related => format!("{} is related to {}", l.from, l.to),
    }
}

fn files_text(files: &[String]) -> String {
    match files {
        [] => "the same files".into(),
        [one] => one.clone(),
        [one, rest @ ..] => format!("{one} and {}", plural(rest.len(), "more file")),
    }
}

/// A box's two lines: the glyph, id, status and what it holds; then the title.
pub fn cell_lines(n: &MapNode) -> (String, String) {
    let st = status_of(n);
    let word = if n.cycle { "cycle" } else { st.label() };
    let holds = if n.holds > 0 {
        format!(" · holds {}", n.holds)
    } else {
        String::new()
    };
    (
        format!("{} {} · {word}{holds}", st.glyph(), clip(&n.id, 14)),
        clip(&n.title, 27),
    )
}

/// What a screen reader hears for a box, and the detail line's words.
pub fn node_text(m: &WorkMap, n: &MapNode) -> String {
    let st = status_of(n);
    let lane = m
        .lanes
        .get(n.lane as usize)
        .map(|l| l.label.as_str())
        .unwrap_or("");
    let mut s = format!("{}, {}: {}, in {lane}", n.id, n.title, st.label());
    if let Some(h) = &n.holder {
        s.push_str(&format!(", held by {h}"));
    }
    let waits: Vec<&str> = m
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Waits && l.held && l.to == n.id)
        .map(|l| l.from.as_str())
        .collect();
    if !waits.is_empty() {
        s.push_str(&format!(", waits for {}", waits.join(", ")));
    }
    if n.holds > 0 {
        s.push_str(&format!(
            ", holds back {}",
            plural(n.holds as usize, "item")
        ));
    }
    let shares: Vec<&str> = m
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Shares && (l.from == n.id || l.to == n.id))
        .map(|l| {
            if l.from == n.id {
                l.to.as_str()
            } else {
                l.from.as_str()
            }
        })
        .collect();
    if !shares.is_empty() {
        s.push_str(&format!(", shares files with {}", shares.join(", ")));
    }
    if n.cycle {
        s.push_str(", on a dependency cycle");
    }
    s
}

/// The line over the map: how many items, how many lanes, and what needs a person.
pub fn summary(m: &WorkMap, keep: &[&MapNode]) -> String {
    if m.nodes.is_empty() {
        return "Nothing is open.".into();
    }
    let lanes: BTreeSet<u32> = keep.iter().map(|n| n.lane).collect();
    let count = |want: &[GraphStatus]| keep.iter().filter(|n| want.contains(&status_of(n))).count();
    let mut parts = vec![format!(
        "{} in {}",
        plural(keep.iter().filter(|n| !n.closed).count(), "open item"),
        plural(lanes.len(), "lane")
    )];
    let mut add = |n: usize, word: &str| {
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    };
    add(
        count(&[GraphStatus::NeedsYou, GraphStatus::Failed]),
        "need you",
    );
    add(count(&[GraphStatus::Blocked]), "blocked");
    add(
        count(&[GraphStatus::Held, GraphStatus::InReview]),
        "in progress",
    );
    add(count(&[GraphStatus::Ready]), "ready");
    let mut s = parts.join(", ");
    s.push('.');
    if m.omitted > 0 {
        s.push_str(&format!(
            " {} with no link left out to keep the map readable.",
            plural(m.omitted, "item")
        ));
    }
    s
}

/// A group of the list form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsYou,
    Blocked,
    Moving,
    Ready,
    Waiting,
}

impl Group {
    pub fn key(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs",
            Self::Blocked => "blocked",
            Self::Moving => "moving",
            Self::Ready => "ready",
            Self::Waiting => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Blocked => "Blocked",
            Self::Moving => "In progress",
            Self::Ready => "Ready to start",
            Self::Waiting => "Not accepted yet",
        }
    }
}

fn group_of(n: &MapNode) -> Group {
    match status_of(n) {
        GraphStatus::NeedsYou | GraphStatus::Failed => Group::NeedsYou,
        GraphStatus::Blocked => Group::Blocked,
        GraphStatus::Held | GraphStatus::InReview | GraphStatus::Done => Group::Moving,
        GraphStatus::Ready => Group::Ready,
        _ => Group::Waiting,
    }
}

/// The list form: the same nodes grouped by what they need, the ones holding most first.
pub fn list_groups<'a>(keep: &[&'a MapNode]) -> Vec<(Group, Vec<&'a MapNode>)> {
    let mut by: BTreeMap<Group, Vec<&MapNode>> = BTreeMap::new();
    for n in keep {
        by.entry(group_of(n)).or_default().push(n);
    }
    by.into_iter()
        .map(|(g, mut rows)| {
            rows.sort_by(|a, b| b.holds.cmp(&a.holds).then(a.id.cmp(&b.id)));
            (g, rows)
        })
        .collect()
}

/// What a row says about a node's links, in a few words.
pub fn row_links(m: &WorkMap, n: &MapNode) -> String {
    let mut parts = Vec::new();
    let waits: Vec<&str> = m
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Waits && l.held && l.to == n.id)
        .map(|l| l.from.as_str())
        .collect();
    if !waits.is_empty() {
        parts.push(format!("waits for {}", waits.join(", ")));
    }
    if n.holds > 0 {
        parts.push(format!("holds back {}", plural(n.holds as usize, "item")));
    }
    for l in m.links.iter().filter(|l| l.kind == LinkKind::Shares) {
        if l.from == n.id {
            parts.push(format!("shares {} with {}", files_text(&l.files), l.to));
        } else if l.to == n.id {
            parts.push(format!("shares {} with {}", files_text(&l.files), l.from));
        }
    }
    parts.join(" · ")
}

/// The ids of the drawn cells in reading order: lane by lane, column by column.
pub fn tab_order(cells: &[Cell]) -> Vec<&Cell> {
    let mut out: Vec<&Cell> = cells.iter().collect();
    out.sort_by_key(|c| (c.band, c.col, c.row));
    out
}

#[cfg(test)]
mod tests;
