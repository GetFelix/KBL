//! The slice of a repo's architecture an agent is given with its work: the
//! elements its item sits in, what they are for, what holds them and what
//! they hold, and what they use and are used by, within a budget. The agent
//! reads it in its context instead of the `architecture/` files.
//!
//! A view over the files and one item's say about where its work lands, like
//! [`Architecture::place`]: it adds no record.

use std::collections::BTreeSet;

use serde::Serialize;

use super::{Architecture, Element, Kind, LevelLink, Spot, Why, Work};

/// Most elements one slice holds.
pub const MAX_SLICE_ELEMENTS: usize = 40;
/// Most links one slice holds, across its elements' uses, users and lifted
/// links.
pub const MAX_SLICE_LINKS: usize = 80;
/// Most bytes of JSON one slice takes; elements furthest from a spot go first.
pub const MAX_SLICE_BYTES: usize = 16 << 10;
/// Longest `about` a slice element carries.
pub const MAX_SLICE_ABOUT: usize = 300;
/// Longest signature a slice element carries.
pub const MAX_SLICE_SIGNATURE: usize = 400;

/// How an element came into the slice, nearest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The item's work lands here.
    Spot,
    /// It holds a spot.
    Parent,
    /// A spot holds it.
    Child,
    /// A spot uses it or it uses a spot.
    Neighbour,
}

/// One link from or to a spot, unlifted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SliceLink {
    /// The element at the other end.
    pub other: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// One element of the slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SliceElement {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// For a spot or a declared child.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// For a spot, the ids from the system down to its parent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trail: Vec<String>,
    /// For a spot, what it uses.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<SliceLink>,
    /// For a spot, what uses it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<SliceLink>,
    /// For a spot, its links lifted to the outermost part on the other side,
    /// as the map draws them at that element.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lifted: Vec<LevelLink>,
}

/// Why the item sits nowhere, and what missed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SliceUnplaced {
    pub why: Why,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
}

/// What the bounds left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Cut {
    pub elements: usize,
    pub links: usize,
}

/// The part of the map one item's work touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Slice {
    pub spots: Vec<Spot>,
    pub elements: Vec<SliceElement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unplaced: Option<SliceUnplaced>,
    pub cut: Cut,
}

impl Slice {
    /// The spots' ids and names, for the claim's purpose line.
    pub fn spot_names(&self) -> Vec<(&str, &str)> {
        self.spots
            .iter()
            .filter_map(|s| {
                self.elements
                    .iter()
                    .find(|e| e.id == s.element)
                    .map(|e| (e.id.as_str(), e.name.as_str()))
            })
            .collect()
    }
}

/// `text` cut to at most `max` bytes at a character boundary, with `…` when cut.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

impl Architecture {
    /// The slice of the map one item's work touches.
    pub fn slice(&self, work: &Work) -> Slice {
        let places = self.place(std::slice::from_ref(work));
        let Some(placed) = places.placed.into_iter().next() else {
            let unplaced = places.unplaced.into_iter().next().map(|u| SliceUnplaced {
                why: u.why,
                from: u.from,
            });
            return Slice {
                spots: Vec::new(),
                elements: Vec::new(),
                unplaced: unplaced.or(Some(SliceUnplaced {
                    why: Why::Undeclared,
                    from: Vec::new(),
                })),
                cut: Cut::default(),
            };
        };
        let spots = placed.spots;
        let spot_ids: Vec<&str> = spots.iter().map(|s| s.element.as_str()).collect();
        // Every candidate, nearest first; each element once, at its nearest.
        let mut candidates: Vec<(&Element, Role)> = Vec::new();
        for id in &spot_ids {
            candidates.extend(self.get(id).map(|e| (e, Role::Spot)));
        }
        for id in &spot_ids {
            let parent = self
                .get(id)
                .and_then(|e| e.parent.as_deref())
                .and_then(|p| self.get(p));
            candidates.extend(parent.map(|p| (p, Role::Parent)));
        }
        for id in &spot_ids {
            let Some(e) = self.get(id) else { continue };
            for c in &e.children {
                candidates.extend(
                    self.get(c)
                        .filter(|c| c.kind.declared())
                        .map(|c| (c, Role::Child)),
                );
            }
        }
        for id in &spot_ids {
            for r in &self.relations {
                let other = if r.from == *id {
                    &r.to
                } else if r.to == *id {
                    &r.from
                } else {
                    continue;
                };
                candidates.extend(self.get(other).map(|o| (o, Role::Neighbour)));
            }
        }
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut order: Vec<(&Element, Role)> = candidates
            .into_iter()
            .filter(|(e, _)| seen.insert(e.id.as_str()))
            .collect();

        let mut cut = Cut {
            elements: order.len().saturating_sub(MAX_SLICE_ELEMENTS),
            links: 0,
        };
        order.truncate(MAX_SLICE_ELEMENTS);
        let mut links_left = MAX_SLICE_LINKS;
        let mut take_links = |n: usize| -> usize {
            let kept = n.min(links_left);
            links_left -= kept;
            kept
        };
        let mut elements: Vec<SliceElement> = Vec::with_capacity(order.len());
        for (e, role) in order {
            let mut el = SliceElement {
                id: e.id.clone(),
                kind: e.kind,
                name: e.name.clone(),
                role,
                about: e.about.as_deref().map(|a| clip(a, MAX_SLICE_ABOUT)),
                path: None,
                signature: None,
                trail: Vec::new(),
                uses: Vec::new(),
                used_by: Vec::new(),
                lifted: Vec::new(),
            };
            if matches!(role, Role::Spot | Role::Child) {
                el.path = e.path.clone();
                el.signature = e.signature.as_deref().map(|s| clip(s, MAX_SLICE_SIGNATURE));
            }
            if role == Role::Spot {
                el.trail = self
                    .trail(&e.id)
                    .iter()
                    .filter(|t| t.id != e.id)
                    .map(|t| t.id.clone())
                    .collect();
                let link = |other: &str, about: &Option<String>| SliceLink {
                    other: other.to_owned(),
                    about: about.as_deref().map(|a| clip(a, MAX_SLICE_ABOUT)),
                };
                let uses: Vec<SliceLink> = self
                    .relations
                    .iter()
                    .filter(|r| r.from == e.id)
                    .map(|r| link(&r.to, &r.about))
                    .collect();
                let used_by: Vec<SliceLink> = self
                    .relations
                    .iter()
                    .filter(|r| r.to == e.id)
                    .map(|r| link(&r.from, &r.about))
                    .collect();
                // The frame's own links: what this element as a whole uses and
                // is used by, at the level the map draws it.
                let lifted: Vec<LevelLink> = self
                    .level(&e.id)
                    .map(|l| {
                        l.links
                            .into_iter()
                            .filter(|k| k.from == e.id || k.to == e.id)
                            .map(|mut k| {
                                k.about = k
                                    .about
                                    .into_iter()
                                    .map(|a| clip(&a, MAX_SLICE_ABOUT))
                                    .collect();
                                k
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (list, out) in [(uses, &mut el.uses), (used_by, &mut el.used_by)] {
                    let n = list.len();
                    let kept = take_links(n);
                    cut.links += n - kept;
                    out.extend(list.into_iter().take(kept));
                }
                let n = lifted.len();
                let kept = take_links(n);
                cut.links += n - kept;
                el.lifted = lifted.into_iter().take(kept).collect();
            }
            elements.push(el);
        }
        let mut slice = Slice {
            spots,
            elements,
            unplaced: None,
            cut,
        };
        // Past the byte budget the furthest elements go, never a spot.
        while serde_json::to_vec(&slice).map_or(0, |b| b.len()) > MAX_SLICE_BYTES {
            let Some(last) = slice.elements.last() else {
                break;
            };
            if last.role == Role::Spot {
                break;
            }
            let gone = slice.elements.pop().expect("checked above");
            slice.cut.elements += 1;
            slice.cut.links += gone.uses.len() + gone.used_by.len() + gone.lifted.len();
        }
        slice
    }
}

#[cfg(test)]
mod tests;
