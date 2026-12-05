//! The items under a feature and the links between them, for the dependency graph.

use std::collections::BTreeMap;

use super::State;
use crate::names::ItemId;

/// One link between two items under a feature: `dependent` waits on `prerequisite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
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
            graph.edges.push(GraphEdge {
                prerequisite: to.clone(),
                dependent: from.clone(),
                held: !self.is_closed(from) && self.waits_on(from, to),
                release: self.release_edges.contains(&(from.clone(), to.clone())),
            });
        }
        Some(graph)
    }
}
