//! Structural changes (format 61, #763). Ingest sends the architecture files
//! of a root's request at its head, and the tracker writes what the request
//! does to the repo's structure as `pr_architecture`, bound to that head the
//! way `pr_changes` is. A structural request (a new link between two
//! components, a component or container added, removed or moved, an element
//! a lane rule names) is `high` and never merges by its lane. Each link it
//! adds between components needs a person: until `structure_approved`
//! covers them all, the root is not `merge_ready`, and it waits in Needs you.
//! A request that changed `architecture/` with no read of it on its head yet,
//! or whose read was cut, counts as unknown and waits the same way.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::lanes::{LaneBy, LaneRules, LaneWhy, glob_matches};
use super::{Reject, State};
use crate::architecture::{Edge, Structure};
use crate::names::ItemId;
use crate::work::{
    Actor, FORMAT_V61, MAX_APPROVAL_WHY, MAX_APPROVED_EDGES, MAX_HEAD, MAX_PR_REF, WorkLogged,
};

/// Links a root keeps as approved.
pub const MAX_ROOT_APPROVED: usize = 200;
/// The longest element id a link names.
const MAX_EDGE_ID: usize = 400;

/// What a root's request does to the structure, read on `head`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureNote {
    pub pr: String,
    pub head: String,
    pub base: String,
    /// The offset of the `pr_architecture`.
    pub at: u64,
    pub structure: Structure,
}

/// How the structure of a root's request stands on its current head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StructureView {
    pub head: Option<String>,
    /// Nothing read on this head, though the request changed the
    /// architecture files or its changes were cut; or the read was cut.
    pub unknown: bool,
    /// Links it adds between components, each with whether a person
    /// covered it.
    pub edges: Vec<CoveredEdge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edges_removed: Vec<Edge>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// Touched elements a lane rule's element globs name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<String>,
    /// Elements the request touches, at most the record's bound.
    pub elements: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CoveredEdge {
    #[serde(flatten)]
    pub edge: Edge,
    pub covered: bool,
    /// The current ruling of the root's feature that names the link, when
    /// one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruling: Option<u32>,
}

/// Whether `paths` touch the architecture files.
fn touches_architecture(paths: &[String]) -> bool {
    let dir = format!("{}/", crate::architecture::DIR);
    paths.iter().any(|p| p.starts_with(&dir))
}

pub(super) fn edge_ok(e: &Edge) -> bool {
    let ok =
        |s: &str| !s.is_empty() && s.len() <= MAX_EDGE_ID && !s.chars().any(|c| c.is_control());
    ok(&e.from) && ok(&e.to) && e.from != e.to
}

impl State {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pr_architecture(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        pr: &str,
        head: &str,
        base: &str,
        structure: &Structure,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        let ok_ref =
            |s: &str| !s.is_empty() && s.len() <= MAX_HEAD && !s.contains(char::is_whitespace);
        if pr.is_empty() || pr.len() > MAX_PR_REF || !ok_ref(head) || !ok_ref(base) {
            return Err(Reject::BadArchitecture);
        }
        if !structure.in_bounds()
            || !structure
                .edges_added
                .iter()
                .chain(&structure.edges_removed)
                .all(edge_ok)
        {
            return Err(Reject::BadArchitecture);
        }
        let it = self.item_mut(item)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.pr.as_deref() != Some(pr) {
            return Err(Reject::WrongPr);
        }
        let note = StructureNote {
            pr: pr.to_owned(),
            head: head.to_owned(),
            base: base.to_owned(),
            at: offset,
            structure: structure.clone(),
        };
        if it.structure.as_ref().is_some_and(|n| {
            n.pr == note.pr
                && n.head == note.head
                && n.base == note.base
                && n.structure == note.structure
        }) {
            return Err(Reject::Duplicate);
        }
        it.structure = Some(note);
        Ok(())
    }

    pub(super) fn structure_approved(
        &mut self,
        rec: &WorkLogged,
        item: &ItemId,
        edges: &[Edge],
        why: &str,
    ) -> Result<(), Reject> {
        // Which links may exist is a person's call alone.
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if edges.is_empty() || why.trim().is_empty() {
            return Err(Reject::MissingField);
        }
        if edges.len() > MAX_APPROVED_EDGES {
            return Err(Reject::LimitReached);
        }
        if why.len() > MAX_APPROVAL_WHY {
            return Err(Reject::TooLong);
        }
        if !edges.iter().all(edge_ok) {
            return Err(Reject::BadArchitecture);
        }
        let it = self.item_mut(item)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        let new: Vec<&Edge> = edges
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|e| !it.structure_approved.contains(e))
            .collect();
        if new.is_empty() {
            return Err(Reject::NoChange);
        }
        if it.structure_approved.len() + new.len() > MAX_ROOT_APPROVED {
            return Err(Reject::LimitReached);
        }
        it.structure_approved.extend(new.into_iter().cloned());
        Ok(())
    }

    /// The current ruling of the feature `root` is, or is under, that names
    /// `edge`: the newest, when more than one does. A superseded ruling
    /// covers nothing.
    fn ruling_covering(&self, root: &ItemId, edge: &Edge) -> Option<u32> {
        self.features
            .get(self.feature_of(root)?)?
            .current()
            .filter(|r| r.edges.contains(edge))
            .map(|r| r.n)
            .max()
    }

    /// The head the root's request stands on now: CI's evidence's, else the
    /// one its changes were read on.
    fn structure_head(&self, root: &ItemId) -> Option<String> {
        let r = self.items.get(root)?;
        let pr = r.pr.as_deref()?;
        self.current_evidence(root)
            .map(|e| e.head.clone())
            .or_else(|| {
                r.changes
                    .as_ref()
                    .filter(|c| c.pr == pr)
                    .map(|c| c.head.clone())
            })
    }

    /// How the structure of `root`'s request stands on its current head, or
    /// None below the format, for an item that is not a root with a request,
    /// or when nothing about its structure is known or in question.
    pub fn structure_view(&self, root: &ItemId) -> Option<StructureView> {
        if self.format() < FORMAT_V61 {
            return None;
        }
        let r = self.items.get(root).filter(|r| r.parent.is_none())?;
        let pr = r.pr.as_deref()?;
        // With no evidence and no changes yet, the read names its own head.
        let head = self.structure_head(root).or_else(|| {
            r.structure
                .as_ref()
                .filter(|n| n.pr == pr)
                .map(|n| n.head.clone())
        });
        let note = r
            .structure
            .as_ref()
            .filter(|n| n.pr == pr && head.as_deref() == Some(n.head.as_str()));
        let Some(n) = note else {
            let changes = r
                .changes
                .as_ref()
                .filter(|c| c.pr == pr && head.as_deref() == Some(c.head.as_str()))?;
            if !(changes.truncated || touches_architecture(&changes.paths)) {
                return None;
            }
            return Some(StructureView {
                head,
                unknown: true,
                edges: Vec::new(),
                edges_removed: Vec::new(),
                parts: Vec::new(),
                named: Vec::new(),
                elements: 0,
            });
        };
        let s = &n.structure;
        let rules = r.target.as_ref().and_then(|t| self.lanes_for(t));
        let named: Vec<String> = s
            .elements
            .iter()
            .filter(|id| element_rule(rules, id).is_some())
            .cloned()
            .collect();
        Some(StructureView {
            head,
            unknown: s.truncated,
            edges: s
                .edges_added
                .iter()
                .map(|e| {
                    let ruling = self.ruling_covering(root, e);
                    CoveredEdge {
                        edge: e.clone(),
                        covered: ruling.is_some() || r.structure_approved.contains(e),
                        ruling,
                    }
                })
                .collect(),
            edges_removed: s.edges_removed.clone(),
            parts: s.parts.clone(),
            named,
            elements: s.elements.len(),
        })
    }

    /// Whether every link `root`'s request adds between components is
    /// covered and nothing about its structure is unknown. Always true
    /// below the format.
    pub fn structure_covered(&self, root: &ItemId) -> bool {
        self.structure_view(root)
            .is_none_or(|v| !v.unknown && v.edges.iter().all(|e| e.covered))
    }

    /// Why `root`'s request is `high` for its structure, or None when it is
    /// not: the first new link, part or named element, or unknown.
    pub(super) fn structure_lane(&self, root: &ItemId) -> Option<LaneWhy> {
        let v = self.structure_view(root)?;
        let rules = self
            .items
            .get(root)
            .and_then(|r| r.target.as_ref())
            .and_then(|t| self.lanes_for(t));
        if v.unknown {
            return Some(LaneWhy {
                element: None,
                ..LaneWhy::by(LaneBy::NoChanges)
            });
        }
        if let Some(e) = v.edges.first() {
            return Some(LaneWhy {
                element: Some(e.edge.to_string()),
                ..LaneWhy::by(LaneBy::Structure)
            });
        }
        if let Some(p) = v.parts.first() {
            return Some(LaneWhy {
                element: Some(p.clone()),
                ..LaneWhy::by(LaneBy::Structure)
            });
        }
        let id = v.named.first()?;
        Some(LaneWhy {
            rule: element_rule(rules, id),
            element: Some(id.clone()),
            ..LaneWhy::by(LaneBy::Element)
        })
    }
}

/// The index of the first lane rule whose element globs match `id`.
fn element_rule(rules: Option<&LaneRules>, id: &str) -> Option<usize> {
    rules?
        .rules
        .iter()
        .position(|r| r.elements.iter().any(|g| glob_matches(g, id)))
}
