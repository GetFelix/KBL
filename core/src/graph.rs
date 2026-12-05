//! Layout and reading of a feature's dependency graph.
//!
//! Plain functions over item ids and "prerequisite before dependent" pairs, so
//! the dashboard (as wasm), the tests and the performance budget run the same
//! code. The fold decides which edges still hold; this module only arranges and
//! reads them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::names::ItemId;

/// Layout passes over the columns. A few are enough for a graph of this size.
const SWEEPS: usize = 4;

/// Where a node sits: its column counts the longest chain behind it, so what
/// can start is in column 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub col: u32,
    pub row: u32,
}

/// Node positions, stable while the nodes and edges stay the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub cells: BTreeMap<ItemId, Cell>,
    pub columns: u32,
    pub rows: u32,
    /// Nodes on a cycle. They sit in column 0 and take no part in ordering.
    pub cyclic: Vec<ItemId>,
    /// Nodes that only wait, directly or not, on a cycle. They are placed like the cycle's.
    pub behind_cycle: Vec<ItemId>,
}

/// Places `nodes` in columns and rows. `edges` are `(prerequisite, dependent)`
/// and any naming a node outside `nodes` is ignored. The result depends only on
/// the nodes and edges, never on an earlier layout, so a live log and a fresh
/// load draw the same picture.
pub fn layout(nodes: &[ItemId], edges: &[(ItemId, ItemId)]) -> Layout {
    let ids: Vec<&ItemId> = nodes.iter().collect::<BTreeSet<_>>().into_iter().collect();
    let index: BTreeMap<&ItemId, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let n = ids.len();
    let mut preds = vec![Vec::new(); n];
    let mut succs = vec![Vec::new(); n];
    for (p, d) in edges {
        if let (Some(&p), Some(&d)) = (index.get(p), index.get(d))
            && p != d
        {
            preds[d].push(p);
            succs[p].push(d);
        }
    }
    for list in preds.iter_mut().chain(succs.iter_mut()) {
        list.sort_unstable();
        list.dedup();
    }

    let (col, order) = columns(&preds, &succs);
    let in_order: BTreeSet<usize> = order.iter().copied().collect();
    let columns_n = in_order.iter().map(|&v| col[v] + 1).max().unwrap_or(1);
    let mut by_col: Vec<Vec<usize>> = vec![Vec::new(); columns_n];
    for (v, &c) in col.iter().enumerate() {
        by_col[if in_order.contains(&v) { c } else { 0 }].push(v);
    }

    let mut pos: Vec<usize> = vec![0; n];
    let place = |by_col: &[Vec<usize>], pos: &mut [usize]| {
        for list in by_col {
            for (i, &v) in list.iter().enumerate() {
                pos[v] = i;
            }
        }
    };
    place(&by_col, &mut pos);
    for sweep in 0..SWEEPS {
        let down = sweep % 2 == 0;
        let range: Vec<usize> = if down {
            (1..by_col.len()).collect()
        } else {
            (0..by_col.len().saturating_sub(1)).rev().collect()
        };
        for c in range {
            let links = if down { &preds } else { &succs };
            let key = |v: usize| -> f64 {
                let near: Vec<usize> = links[v]
                    .iter()
                    .copied()
                    .filter(|&u| in_order.contains(&u))
                    .collect();
                if near.is_empty() {
                    pos[v] as f64
                } else {
                    near.iter().map(|&u| pos[u] as f64).sum::<f64>() / near.len() as f64
                }
            };
            let mut keyed: Vec<(f64, usize, usize)> =
                by_col[c].iter().map(|&v| (key(v), pos[v], v)).collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            by_col[c] = keyed.into_iter().map(|k| k.2).collect();
            place(&by_col, &mut pos);
        }
    }

    let mut cells = BTreeMap::new();
    for (c, list) in by_col.iter().enumerate() {
        for (r, &v) in list.iter().enumerate() {
            cells.insert(
                ids[v].clone(),
                Cell {
                    col: c as u32,
                    row: r as u32,
                },
            );
        }
    }
    // Of the nodes Kahn left, those that reach themselves are on a cycle.
    let reaches_self = |v: usize| {
        let mut seen = vec![false; n];
        let mut stack = vec![v];
        while let Some(x) = stack.pop() {
            for &y in &succs[x] {
                if y == v {
                    return true;
                }
                if !seen[y] {
                    seen[y] = true;
                    stack.push(y);
                }
            }
        }
        false
    };
    let left: Vec<usize> = (0..n).filter(|v| !in_order.contains(v)).collect();
    let (cyclic, behind_cycle): (Vec<usize>, Vec<usize>) =
        left.into_iter().partition(|&v| reaches_self(v));
    let named = |list: Vec<usize>| list.into_iter().map(|v| ids[v].clone()).collect();
    Layout {
        columns: if n == 0 { 0 } else { by_col.len() as u32 },
        rows: by_col.iter().map(Vec::len).max().unwrap_or(0) as u32,
        cells,
        cyclic: named(cyclic),
        behind_cycle: named(behind_cycle),
    }
}

/// Each node's column (the longest chain behind it) and a topological order of
/// the nodes that are not on a cycle.
fn columns(preds: &[Vec<usize>], succs: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let n = preds.len();
    let mut left: Vec<usize> = preds.iter().map(Vec::len).collect();
    let mut col = vec![0; n];
    let mut order = Vec::with_capacity(n);
    let mut ready: Vec<usize> = (0..n).filter(|&v| left[v] == 0).collect();
    while let Some(v) = ready.pop() {
        order.push(v);
        for &d in &succs[v] {
            col[d] = col[d].max(col[v] + 1);
            left[d] -= 1;
            if left[d] == 0 {
                ready.push(d);
            }
        }
    }
    (col, order)
}

/// What the graph says about the open work in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    /// The longest chain of open items that each wait for the one before. Empty
    /// when no open item waits for another.
    pub critical: Vec<ItemId>,
    /// How many open items each open item holds back, directly or through others.
    /// Only an item that holds at least one is listed.
    pub holds: BTreeMap<ItemId, usize>,
    /// The open items that must finish before an open item can start, as far
    /// back as the chain goes. Only an item that waits is listed.
    pub chains: BTreeMap<ItemId, Vec<ItemId>>,
    /// `ready` in the order to start them: those on the critical path, then the
    /// ones that hold the most back, then by id.
    pub ready: Vec<ItemId>,
}

/// Reads the open part of the graph. `open` are the items not finished, `held`
/// the `(prerequisite, dependent)` pairs that still hold the dependent back, and
/// `ready` the items nothing holds back. A pair naming an item outside `open`
/// is ignored.
pub fn read(
    open: &BTreeSet<ItemId>,
    held: &[(ItemId, ItemId)],
    ready: &BTreeSet<ItemId>,
) -> Reading {
    let ids: Vec<&ItemId> = open.iter().collect();
    let index: BTreeMap<&ItemId, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let n = ids.len();
    let mut preds = vec![Vec::new(); n];
    let mut succs = vec![Vec::new(); n];
    for (p, d) in held {
        if let (Some(&p), Some(&d)) = (index.get(p), index.get(d))
            && p != d
        {
            preds[d].push(p);
            succs[p].push(d);
        }
    }
    for list in preds.iter_mut().chain(succs.iter_mut()) {
        list.sort_unstable();
        list.dedup();
    }

    let reach = |links: &[Vec<usize>], from: usize| -> Vec<usize> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(x) = stack.pop() {
            for &y in &links[x] {
                if y != from && seen.insert(y) {
                    stack.push(y);
                }
            }
        }
        seen.into_iter().collect()
    };
    let mut holds = BTreeMap::new();
    let mut chains = BTreeMap::new();
    for v in 0..n {
        let after = reach(&succs, v).len();
        if after > 0 {
            holds.insert(ids[v].clone(), after);
        }
        let before = reach(&preds, v);
        if !before.is_empty() {
            chains.insert(
                ids[v].clone(),
                before.into_iter().map(|u| ids[u].clone()).collect(),
            );
        }
    }

    // Longest chain: ids are sorted, so ties take the smaller id.
    let (_, topo) = columns(&preds, &succs);
    let mut len = vec![1usize; n];
    let mut back: Vec<Option<usize>> = vec![None; n];
    for &v in &topo {
        for &p in &preds[v] {
            if len[p] + 1 > len[v] {
                len[v] = len[p] + 1;
                back[v] = Some(p);
            }
        }
    }
    let mut critical = Vec::new();
    if let Some(&end) = topo
        .iter()
        .rev()
        .max_by_key(|&&v| (len[v], std::cmp::Reverse(v)))
        && len[end] > 1
    {
        let mut at = Some(end);
        while let Some(v) = at {
            critical.push(ids[v].clone());
            at = back[v];
        }
        critical.reverse();
    }

    let on_path: BTreeSet<&ItemId> = critical.iter().collect();
    let mut ready: Vec<ItemId> = ready
        .iter()
        .filter(|r| open.contains(*r))
        .cloned()
        .collect();
    ready.sort_by_key(|r| {
        (
            !on_path.contains(r),
            std::cmp::Reverse(holds.get(r).copied().unwrap_or(0)),
            r.clone(),
        )
    });
    Reading {
        critical,
        holds,
        chains,
        ready,
    }
}

#[cfg(test)]
mod tests;
