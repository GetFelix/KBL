//! What a request does to a repo's structure (#763): the links it adds or
//! removes between components (or containers), the components and
//! containers it adds, removes or moves, and every element it touches.
//!
//! Links are lifted as the map lifts them: each end of a `uses` goes up to
//! its nearest component, or its container when it sits in no component.
//! A link inside one component lifts to nothing, so adding a method that
//! calls its neighbour is no structural change. The ends are read in the
//! tree the link is in: the new tree for an added link, the old one for a
//! removed one.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{Architecture, Kind, diff};

/// The most lifted links of each side, parts and touched elements a
/// structure keeps; past any of them it says it is truncated.
pub const MAX_STRUCTURE_EDGES: usize = 200;
pub const MAX_STRUCTURE_PARTS: usize = 200;
pub const MAX_STRUCTURE_ELEMENTS: usize = 1000;

/// A lifted link between two components or containers, by full id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
}

impl std::fmt::Display for Edge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} -> {}", self.from, self.to)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Structure {
    /// Links between two different components or containers that the
    /// request adds: these need a person's ruling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges_added: Vec<Edge>,
    /// Links between two different components or containers it removes:
    /// shown, never held.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges_removed: Vec<Edge>,
    /// Containers and components added, removed or moved (both ids).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// Every element added, removed, moved (both ids) or edited, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<String>,
    /// The delta or a list was cut: what the request does to the structure
    /// is not fully known.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl Structure {
    /// Whether the request changes the structure on its own terms: a new
    /// cross-component link, a part added, removed or moved, or a cut list.
    /// Element globs a person set are matched by the reader.
    pub fn structural(&self) -> bool {
        !self.edges_added.is_empty() || !self.parts.is_empty() || self.truncated
    }

    /// Whether it is within the bounds a record takes.
    pub fn in_bounds(&self) -> bool {
        self.edges_added.len() <= MAX_STRUCTURE_EDGES
            && self.edges_removed.len() <= MAX_STRUCTURE_EDGES
            && self.parts.len() <= MAX_STRUCTURE_PARTS
            && self.elements.len() <= MAX_STRUCTURE_ELEMENTS
    }
}

/// The component `id` sits in, or its container when it is in none. None
/// for the system, or an id the tree does not hold.
pub fn lift(tree: &Architecture, id: &str) -> Option<String> {
    let trail = tree.trail(id);
    trail
        .iter()
        .find(|e| e.kind == Kind::Component)
        .or_else(|| trail.iter().find(|e| e.kind == Kind::Container))
        .map(|e| e.id.clone())
}

fn lifted(tree: &Architecture, from: &str, to: &str) -> Option<Edge> {
    let (a, b) = (lift(tree, from)?, lift(tree, to)?);
    // A part using what it holds, or the other way, is one part's business.
    let inside = |x: &str, y: &str| y.starts_with(&format!("{x}/"));
    (a != b && !inside(&a, &b) && !inside(&b, &a)).then_some(Edge { from: a, to: b })
}

/// What going from `old` to `new` does to the structure.
pub fn structure(old: &Architecture, new: &Architecture) -> Structure {
    let delta = diff(old, new);
    let mut truncated = delta.truncated;
    let mut added: BTreeSet<Edge> = BTreeSet::new();
    for l in &delta.uses_added {
        if let Some(e) = lifted(new, &l.from, &l.to) {
            added.insert(e);
        }
    }
    let mut removed: BTreeSet<Edge> = BTreeSet::new();
    for l in &delta.uses_removed {
        if let Some(e) = lifted(old, &l.from, &l.to) {
            removed.insert(e);
        }
    }
    // A link both removed and added after lifting is one that stayed.
    let kept: BTreeSet<Edge> = added.intersection(&removed).cloned().collect();
    added.retain(|e| !kept.contains(e));
    removed.retain(|e| !kept.contains(e));
    let part = |k: Kind| matches!(k, Kind::Container | Kind::Component);
    let kind_in = |tree: &Architecture, id: &str| tree.get(id).map(|e| e.kind);
    let mut parts: BTreeSet<String> = BTreeSet::new();
    let mut elements: BTreeSet<String> = BTreeSet::new();
    for a in &delta.added {
        if part(a.kind) {
            parts.insert(a.id.clone());
        }
        elements.insert(a.id.clone());
    }
    for id in &delta.removed {
        if kind_in(old, id).is_some_and(part) {
            parts.insert(id.clone());
        }
        elements.insert(id.clone());
    }
    for m in &delta.moved {
        if kind_in(new, &m.to).is_some_and(part) {
            parts.insert(m.from.clone());
            parts.insert(m.to.clone());
        }
        elements.insert(m.from.clone());
        elements.insert(m.to.clone());
    }
    elements.extend(delta.edited.iter().cloned());
    let mut cut = |n: usize, max: usize| {
        if n > max {
            truncated = true;
        }
    };
    cut(added.len(), MAX_STRUCTURE_EDGES);
    cut(removed.len(), MAX_STRUCTURE_EDGES);
    cut(parts.len(), MAX_STRUCTURE_PARTS);
    cut(elements.len(), MAX_STRUCTURE_ELEMENTS);
    Structure {
        edges_added: added.into_iter().take(MAX_STRUCTURE_EDGES).collect(),
        edges_removed: removed.into_iter().take(MAX_STRUCTURE_EDGES).collect(),
        parts: parts.into_iter().take(MAX_STRUCTURE_PARTS).collect(),
        elements: elements.into_iter().take(MAX_STRUCTURE_ELEMENTS).collect(),
        truncated,
    }
}

#[cfg(test)]
mod tests;
