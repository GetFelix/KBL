//! The items under a feature and the links between them, for the dependency graph.

use std::collections::BTreeMap;

use super::State;
use crate::names::{ItemId, Key};

/// Where a link came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeKind {
    /// `depends_on`, or an edge a person added.
    Hard {
        /// Who added it and why, for an edge a person added with `edge_added`.
        added: Option<(Key, String)>,
    },
    /// Derived by the fold from the feature's docs, with the reason.
    Derived { reason: String },
}

/// A derived edge the fold left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotApplied {
    pub prerequisite: ItemId,
    pub dependent: ItemId,
    /// A cycle with the edges already placed, or else the per-item cap.
    pub cycle: bool,
    pub reason: String,
}

/// One link between two items under a feature: `dependent` waits on `prerequisite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub kind: EdgeKind,
    pub prerequisite: ItemId,
    pub dependent: ItemId,
    /// Whether it still holds `dependent` back now.
    pub held: bool,
    /// Whether it waits for a release and not a merge.
    pub release: bool,
}

/// What the dependency graph of one feature is drawn from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureGraph {
    /// The items under the feature, in id order.
    pub nodes: Vec<ItemId>,
    /// Links between two of them, in id order.
    pub edges: Vec<GraphEdge>,
    /// What an item waits on that is not under this feature, open or not.
    pub outside: BTreeMap<ItemId, Vec<ItemId>>,
    /// Derived edges that hold nothing: skipped for a cycle or left out over the cap.
    pub not_applied: Vec<NotApplied>,
    /// Pairs of items that both change one doc, with the doc's path, and
    /// pairs of open items that link one code symbol, with the symbol.
    pub overlaps: Vec<(ItemId, ItemId, String)>,
}

impl State {
    /// The graph of feature `id`, or None for an id that is no feature. The
    /// feature item itself is not a node: its items are.
    pub fn feature_graph(&self, id: &ItemId) -> Option<FeatureGraph> {
        self.features.get(id)?;
        let nodes: Vec<ItemId> = self
            .items
            .values()
            .filter(|i| i.root == *id && i.id != *id)
            .map(|i| i.id.clone())
            .collect();
        let docs = self.features.get(id).map(|f| &f.docs);
        let hand = docs.map_or(&[][..], |d| d.hand_edges.as_slice());
        let mut graph = FeatureGraph {
            nodes,
            ..FeatureGraph::default()
        };
        for (from, to) in &self.edges {
            if graph.nodes.binary_search(from).is_err() {
                continue;
            }
            if graph.nodes.binary_search(to).is_err() {
                graph
                    .outside
                    .entry(from.clone())
                    .or_default()
                    .push(to.clone());
                continue;
            }
            let added = hand.iter().find(|e| e.item == *from && e.on == *to);
            graph.edges.push(GraphEdge {
                kind: EdgeKind::Hard {
                    added: added.map(|e| (e.by.clone(), e.why.clone())),
                },
                prerequisite: to.clone(),
                dependent: from.clone(),
                held: !self.is_closed(from) && self.waits_on(from, to),
                release: self.release_edges.contains(&(from.clone(), to.clone())),
            });
        }
        if let Some(d) = docs {
            for e in &d.derived.applied {
                graph.edges.push(GraphEdge {
                    kind: EdgeKind::Derived {
                        reason: self.derived_reason(id, e),
                    },
                    prerequisite: e.prerequisite.clone(),
                    dependent: e.waiter.clone(),
                    held: !self.is_closed(&e.waiter) && self.waits_on(&e.waiter, &e.prerequisite),
                    release: false,
                });
            }
            let left_out = |list: &[super::DerivedEdge], cycle: bool| {
                list.iter()
                    .map(|e| NotApplied {
                        prerequisite: e.prerequisite.clone(),
                        dependent: e.waiter.clone(),
                        cycle,
                        reason: self.derived_reason(id, e),
                    })
                    .collect::<Vec<_>>()
            };
            graph.not_applied = left_out(&d.derived.skipped, true);
            graph
                .not_applied
                .extend(left_out(&d.derived.omitted, false));
            graph.overlaps = d
                .derived
                .overlaps
                .iter()
                .map(|o| {
                    let path = d
                        .docs
                        .get(&o.doc)
                        .map_or_else(String::new, |x| x.path.clone());
                    (o.a.clone(), o.b.clone(), path)
                })
                .collect();
            // Two open items that link one code symbol, named by the symbol.
            graph.overlaps.extend(self.code_overlaps(id));
        }
        Some(graph)
    }
}
