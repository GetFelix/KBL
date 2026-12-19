//! One level of the architecture, as the map draws it: an element's parts,
//! the links between them, and what outside it they use or are used by.
//!
//! Links are lifted, as C4 draws them: a relation between two elements deep
//! inside two parts is drawn between the parts, and one that leaves the
//! element is drawn to the outermost part of the other side that is not
//! around this element, so looking at `core/work-fold` shows `core/graph`
//! and `tracker`, never the method inside them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Architecture, Element, ElementState, Kind};

/// The most parts one level lists; past it the rest are counted.
pub const MAX_LEVEL_PARTS: usize = 200;

/// One step of the trail from the system down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crumb {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// Which side of the level an outside element is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Inside the element: one of its parts.
    In,
    /// Outside, using the element's parts.
    Users,
    /// Outside, used by the element's parts (or both ways).
    Used,
}

/// One box on the level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// How many elements it holds, at every depth: what drilling in shows.
    pub inside: usize,
    pub side: Side,
    /// Its column: parts that use others sit left of what they use.
    pub col: u32,
    /// Planned or retiring, when the files say so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ElementState>,
    /// Declared `uses` that break a rule, from this part or anything in it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub violations: usize,
    /// The rules, by index in [`Level::rules`], whose `deny` side covers it:
    /// what it must not use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<usize>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One lifted link between two boxes. A link whose end is the level's own
/// element is drawn to the edge of the frame around the parts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LevelLink {
    pub from: String,
    pub to: String,
    /// How many relations it stands for.
    pub count: usize,
    /// What the relations say, up to three.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<String>,
    /// Every relation it stands for is planned.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub planned: bool,
    /// The rules, by index in [`Level::rules`], that a relation it stands
    /// for breaks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violates: Vec<usize>,
}

/// A rule as a level shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelRule {
    pub deny: Vec<String>,
    pub uses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Its `deny` side covers the element shown: its parts must not use
    /// what `uses` names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub here: bool,
}

/// What the map shows at one element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level {
    pub at: Crumb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// From the system down to the parent of `at`.
    pub trail: Vec<Crumb>,
    pub parts: Vec<Part>,
    pub links: Vec<LevelLink>,
    /// The element's own uses and users, unlifted, for a leaf's detail.
    pub uses: Vec<Crumb>,
    pub used_by: Vec<Crumb>,
    /// Parts left out past [`MAX_LEVEL_PARTS`].
    pub omitted: usize,
    /// The files' rules, in their order, each marked when it covers the
    /// element shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<LevelRule>,
}

impl Architecture {
    /// The level at `id`, or `None` when no element has it.
    pub fn level(&self, id: &str) -> Option<Level> {
        let at = self.get(id)?;
        let index: BTreeMap<&str, &Element> =
            self.elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let crumb = |e: &Element| Crumb {
            id: e.id.clone(),
            name: e.name.clone(),
            kind: e.kind,
        };
        let ancestors = |e: &str| -> Vec<&str> {
            let mut out = vec![];
            let mut cur = index.get(e).copied();
            while let Some(x) = cur {
                out.push(x.id.as_str());
                cur = x.parent.as_deref().and_then(|p| index.get(p).copied());
            }
            out.reverse();
            out
        };
        let at_line = ancestors(id);
        let under_at = |e: &str| -> Option<&str> {
            // The part (child of `at`) that `e` sits in.
            let line = ancestors(e);
            if line.len() > at_line.len() && line[..at_line.len()] == at_line[..] {
                Some(line[at_line.len()])
            } else {
                None
            }
        };
        let outside_of = |e: &str| -> Option<&str> {
            // The outermost element on `e`'s side that is not around `at`.
            let line = ancestors(e);
            let common = line
                .iter()
                .zip(&at_line)
                .take_while(|(a, b)| a == b)
                .count();
            if common == line.len() {
                None
            } else {
                Some(line[common])
            }
        };

        let mut inside: BTreeMap<&str, usize> = BTreeMap::new();
        for e in &self.elements {
            let line = ancestors(&e.id);
            for a in &line[..line.len().saturating_sub(1)] {
                *inside.entry(a).or_default() += 1;
            }
        }

        // Each broken rule by the relation that breaks it.
        let mut broken: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
        let violations = self.declared_violations();
        for v in &violations {
            if let Some(r) = self
                .relations
                .iter()
                .find(|r| r.from == v.from && r.to == v.to)
            {
                broken
                    .entry((r.from.as_str(), r.to.as_str()))
                    .or_default()
                    .push(v.rule);
            }
        }
        type Lifted = (usize, Vec<String>, usize, BTreeSet<usize>);
        let mut links: BTreeMap<(String, String), Lifted> = BTreeMap::new();
        let mut side: BTreeMap<String, Side> = BTreeMap::new();
        for r in &self.relations {
            // The element itself stands in for its edge.
            let from_in = if r.from == id {
                Some(id)
            } else {
                under_at(&r.from)
            };
            let to_in = if r.to == id {
                Some(id)
            } else {
                under_at(&r.to)
            };
            let (from, to) = match (from_in, to_in) {
                (Some(a), Some(b)) if a != b => (a.to_owned(), b.to_owned()),
                (Some(_), Some(_)) => continue,
                (Some(a), None) => {
                    let Some(b) = outside_of(&r.to) else { continue };
                    side.insert(b.to_owned(), Side::Used);
                    (a.to_owned(), b.to_owned())
                }
                (None, Some(b)) => {
                    let Some(a) = outside_of(&r.from) else {
                        continue;
                    };
                    side.entry(a.to_owned()).or_insert(Side::Users);
                    (a.to_owned(), b.to_owned())
                }
                (None, None) => continue,
            };
            let l = links.entry((from, to)).or_default();
            l.0 += 1;
            if r.planned {
                l.2 += 1;
            }
            if let Some(rules) = broken.get(&(r.from.as_str(), r.to.as_str())) {
                l.3.extend(rules.iter().copied());
            }
            if let Some(a) = &r.about
                && l.1.len() < 3
                && !l.1.contains(a)
            {
                l.1.push(a.clone());
            }
        }

        let mut parts: Vec<Part> = Vec::new();
        let part = |e: &Element, side: Side| Part {
            id: e.id.clone(),
            kind: e.kind,
            name: e.name.clone(),
            about: e.about.clone(),
            path: e.path.clone(),
            signature: e.signature.clone(),
            inside: inside.get(e.id.as_str()).copied().unwrap_or(0),
            side,
            col: 0,
            state: e.state,
            violations: violations
                .iter()
                .filter(|v| super::under(&v.from, &e.id))
                .count(),
            rules: self
                .rules
                .iter()
                .enumerate()
                .filter(|(_, r)| r.deny.iter().any(|p| super::applies(p, &e.id)))
                .map(|(i, _)| i)
                .collect(),
        };
        for c in &at.children {
            if let Some(e) = index.get(c.as_str()) {
                parts.push(part(e, Side::In));
            }
        }
        for (id, s) in &side {
            if let Some(e) = index.get(id.as_str()) {
                parts.push(part(e, *s));
            }
        }
        let omitted = parts.len().saturating_sub(MAX_LEVEL_PARTS);
        if omitted > 0 {
            // Keep linked parts first.
            let linked: BTreeSet<&str> = links
                .keys()
                .flat_map(|(a, b)| [a.as_str(), b.as_str()])
                .collect();
            parts.sort_by_key(|p| !linked.contains(p.id.as_str()));
            parts.truncate(MAX_LEVEL_PARTS);
        }
        let mut kept: BTreeSet<String> = parts.iter().map(|p| p.id.clone()).collect();
        kept.insert(id.to_owned());
        let links: Vec<LevelLink> = links
            .into_iter()
            .filter(|((a, b), _)| kept.contains(a) && kept.contains(b))
            .map(
                |((from, to), (count, about, planned, violates))| LevelLink {
                    from,
                    to,
                    count,
                    about,
                    planned: planned == count,
                    violates: violates.into_iter().collect(),
                },
            )
            .collect();

        // Columns: what uses sits left of what it uses. Longest path from a
        // part nothing in the level uses, over the links left once each
        // cycle loses the link that closes it (found depth first, in the
        // parts' order), so parts that use each other sit side by side
        // rather than pushing each other right.
        let mut col: BTreeMap<&str, u32> = parts.iter().map(|p| (p.id.as_str(), 0)).collect();
        let inner: Vec<(&str, &str)> = links
            .iter()
            .filter(|l| l.from != id && l.to != id)
            .map(|l| (l.from.as_str(), l.to.as_str()))
            .collect();
        let forward = acyclic(
            &parts.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            &inner,
        );
        for _ in 0..parts.len().min(64) {
            let mut moved = false;
            for (a, b) in &forward {
                let next = col[a] + 1;
                if col[b] < next {
                    col.insert(b, next);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        let cols: BTreeMap<String, u32> = col.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        for p in &mut parts {
            p.col = cols[&p.id];
        }
        parts.sort_by(|a, b| (a.col, a.side, &a.id).cmp(&(b.col, b.side, &b.id)));

        let mut uses = Vec::new();
        let mut used_by = Vec::new();
        for r in &self.relations {
            if r.from == id
                && let Some(e) = index.get(r.to.as_str())
            {
                uses.push(crumb(e));
            }
            if r.to == id
                && let Some(e) = index.get(r.from.as_str())
            {
                used_by.push(crumb(e));
            }
        }

        let trail = at_line[..at_line.len() - 1]
            .iter()
            .filter_map(|a| index.get(a).map(|e| crumb(e)))
            .collect();
        Some(Level {
            at: crumb(at),
            about: at.about.clone(),
            path: at.path.clone(),
            signature: at.signature.clone(),
            trail,
            parts,
            links,
            uses,
            used_by,
            omitted,
            rules: self
                .rules
                .iter()
                .map(|r| LevelRule {
                    deny: r.deny.clone(),
                    uses: r.uses.clone(),
                    about: r.about.clone(),
                    here: !id.is_empty() && r.deny.iter().any(|p| super::applies(p, id)),
                })
                .collect(),
        })
    }
}

/// `links` without the ones that close a cycle: a depth-first walk from each
/// of `nodes` in turn drops a link to a node still on its path.
fn acyclic<'a>(nodes: &[&'a str], links: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (a, b) in links {
        out.entry(a).or_default().push(b);
    }
    // 0 unseen, 1 on the path, 2 done.
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut keep = Vec::new();
    for start in nodes {
        if state.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut stack: Vec<(&str, usize)> = vec![(start, 0)];
        state.insert(start, 1);
        while let Some((at, i)) = stack.pop() {
            let next = out.get(at).and_then(|v| v.get(i)).copied();
            match next {
                Some(to) => {
                    stack.push((at, i + 1));
                    match state.get(to).copied().unwrap_or(0) {
                        1 => {}
                        0 => {
                            keep.push((at, to));
                            state.insert(to, 1);
                            stack.push((to, 0));
                        }
                        _ => keep.push((at, to)),
                    }
                }
                None => {
                    state.insert(at, 2);
                }
            }
        }
    }
    keep
}
