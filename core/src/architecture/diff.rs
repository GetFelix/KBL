//! What changed between two reads of a repo's architecture files: the parts
//! added, removed, moved and edited, and the `uses` links added and removed.
//! Ids and paths are structure and go in the delta; the text of `about`,
//! `signature` and `symbol` stays in the stored tree, and an element whose
//! text changed is only named in `edited`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Architecture, Element, Kind};

/// The most entries a delta lists across its lists. Past it the lists stop,
/// the counts stay whole and `truncated` says so.
pub const MAX_DELTA_ENTRIES: usize = 2000;

/// An element that is new.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Added {
    pub id: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// An element whose id changed and nothing else that says what it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

/// One `uses` link.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Link {
    pub from: String,
    pub to: String,
}

/// How many of each change there were, whether or not the lists hold them all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeltaCounts {
    pub added: u32,
    pub removed: u32,
    pub moved: u32,
    pub edited: u32,
    pub uses_added: u32,
    pub uses_removed: u32,
}

impl DeltaCounts {
    pub fn total(&self) -> u64 {
        [
            self.added,
            self.removed,
            self.moved,
            self.edited,
            self.uses_added,
            self.uses_removed,
        ]
        .iter()
        .map(|n| u64::from(*n))
        .sum()
    }
}

/// What changed from one tree to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<Added>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<Moved>,
    /// Kept ids whose name, kind, path, symbol, signature or about changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses_added: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses_removed: Vec<Link>,
    pub counts: DeltaCounts,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl Delta {
    /// Whether the two trees were the same.
    pub fn is_empty(&self) -> bool {
        self.counts.total() == 0
    }

    /// Entries the lists hold.
    pub fn listed(&self) -> usize {
        self.added.len()
            + self.removed.len()
            + self.moved.len()
            + self.edited.len()
            + self.uses_added.len()
            + self.uses_removed.len()
    }
}

/// An element's own key: the last segment of its id.
fn key(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// Whether `a`, removed, and `b`, added, are the same element under a new
/// id: the same kind and key, and the same path, or for a declared kind the
/// same symbol.
fn same_element(a: &Element, b: &Element) -> bool {
    if a.kind != b.kind || key(&a.id) != key(&b.id) {
        return false;
    }
    if a.kind.declared() && a.symbol.is_some() && a.symbol == b.symbol {
        return true;
    }
    a.path.is_some() && a.path == b.path
}

fn edited(a: &Element, b: &Element) -> bool {
    a.name != b.name
        || a.kind != b.kind
        || a.path != b.path
        || a.symbol != b.symbol
        || a.signature != b.signature
        || a.about != b.about
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What changed from `old` to `new`. A first read diffs against an empty
/// tree, so every element and link is added.
pub fn diff(old: &Architecture, new: &Architecture) -> Delta {
    let before: BTreeMap<&str, &Element> =
        old.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let after: BTreeMap<&str, &Element> = new.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut gone: Vec<&Element> = before
        .iter()
        .filter(|(id, _)| !after.contains_key(*id))
        .map(|(_, e)| *e)
        .collect();
    let mut fresh: Vec<&Element> = after
        .iter()
        .filter(|(id, _)| !before.contains_key(*id))
        .map(|(_, e)| *e)
        .collect();
    let mut moved = Vec::new();
    // Each removed element pairs with the first new one that is the same
    // element; ids are sorted, so the pairing does not depend on file order.
    gone.retain(|g| match fresh.iter().position(|f| same_element(g, f)) {
        Some(i) => {
            let f = fresh.remove(i);
            moved.push(Moved {
                from: g.id.clone(),
                to: f.id.clone(),
            });
            false
        }
        None => true,
    });
    let edited: Vec<String> = after
        .iter()
        .filter_map(|(id, b)| {
            let a = before.get(id)?;
            edited(a, b).then(|| (*id).to_owned())
        })
        .collect();
    let links = |t: &Architecture| -> BTreeSet<Link> {
        t.relations
            .iter()
            .map(|r| Link {
                from: r.from.clone(),
                to: r.to.clone(),
            })
            .collect()
    };
    let (was, now) = (links(old), links(new));
    let uses_added: Vec<Link> = now.difference(&was).cloned().collect();
    let uses_removed: Vec<Link> = was.difference(&now).cloned().collect();
    let added: Vec<Added> = fresh
        .iter()
        .map(|e| Added {
            id: e.id.clone(),
            kind: e.kind,
            path: e.path.clone(),
        })
        .collect();
    let removed: Vec<String> = gone.iter().map(|e| e.id.clone()).collect();
    let counts = DeltaCounts {
        added: count(added.len()),
        removed: count(removed.len()),
        moved: count(moved.len()),
        edited: count(edited.len()),
        uses_added: count(uses_added.len()),
        uses_removed: count(uses_removed.len()),
    };
    let mut d = Delta {
        added,
        removed,
        moved,
        edited,
        uses_added,
        uses_removed,
        counts,
        truncated: false,
    };
    cut(&mut d, MAX_DELTA_ENTRIES);
    d
}

/// Cuts the lists to `max` entries in all, in the order they are declared,
/// and marks the delta truncated when anything was cut.
fn cut(d: &mut Delta, max: usize) {
    let mut left = max;
    let mut take = |len: usize| {
        let n = len.min(left);
        left -= n;
        n
    };
    let n = take(d.added.len());
    d.truncated |= n < d.added.len();
    d.added.truncate(n);
    let n = take(d.removed.len());
    d.truncated |= n < d.removed.len();
    d.removed.truncate(n);
    let n = take(d.moved.len());
    d.truncated |= n < d.moved.len();
    d.moved.truncate(n);
    let n = take(d.edited.len());
    d.truncated |= n < d.edited.len();
    d.edited.truncate(n);
    let n = take(d.uses_added.len());
    d.truncated |= n < d.uses_added.len();
    d.uses_added.truncate(n);
    let n = take(d.uses_removed.len());
    d.truncated |= n < d.uses_removed.len();
    d.uses_removed.truncate(n);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::architecture::parse;

    fn tree(yaml: &str) -> Architecture {
        let (t, problems) = parse(&[("kbl.yaml".into(), yaml.into())]);
        assert!(problems.is_empty(), "{problems:?}");
        t
    }

    const BASE: &str = r#"format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    about: Records and the fold.
  - kind: container
    id: tracker
    name: kbl-tracker
    path: tracker/
    uses:
      - core
"#;

    #[test]
    fn a_first_read_adds_everything() {
        let d = diff(&Architecture::default(), &tree(BASE));
        assert_eq!(d.counts.added, 3, "{d:?}");
        assert_eq!(d.uses_added.len(), 1);
        assert!(d.removed.is_empty() && d.moved.is_empty() && !d.truncated);
        assert!(diff(&tree(BASE), &tree(BASE)).is_empty());
    }

    #[test]
    fn an_edit_a_new_part_and_a_new_link_are_named() {
        let new = BASE.replace("Records and the fold.", "Records, the fold and the rules.")
            + r#"  - kind: container
    id: ingest
    name: kbl-ingest
    path: ingest/
    uses:
      - tracker
"#;
        let d = diff(&tree(BASE), &tree(&new));
        assert_eq!(d.edited, ["core"]);
        assert_eq!(d.added.len(), 1);
        assert_eq!(d.added[0].id, "ingest");
        assert_eq!(
            d.uses_added,
            [Link {
                from: "ingest".into(),
                to: "tracker".into()
            }]
        );
        let back = diff(&tree(&new), &tree(BASE));
        assert_eq!(back.removed, ["ingest"]);
        assert_eq!(back.uses_removed.len(), 1);
    }

    #[test]
    fn a_part_under_a_new_parent_with_the_same_path_is_a_move() {
        let old = r#"format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    elements:
      - kind: component
        id: fold
        name: The fold
        path: core/src/work_fold.rs
  - kind: container
    id: tracker
    name: kbl-tracker
    path: tracker/
"#;
        let new = r#"format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
  - kind: container
    id: tracker
    name: kbl-tracker
    path: tracker/
    elements:
      - kind: component
        id: fold
        name: The fold
        path: core/src/work_fold.rs
"#;
        let d = diff(&tree(old), &tree(new));
        assert_eq!(
            d.moved,
            [Moved {
                from: "core/fold".into(),
                to: "tracker/fold".into()
            }]
        );
        assert!(d.added.is_empty() && d.removed.is_empty(), "{d:?}");
    }

    /// Replaying deltas from an empty tree gives the last tree's ids and links.
    #[test]
    fn replaying_the_deltas_rebuilds_the_tree() {
        let mid = BASE.replace("    uses:\n      - core\n", "")
            + "  - kind: container\n    id: ingest\n    name: kbl-ingest\n    path: ingest/\n    uses:\n      - core\n";
        let trees = [Architecture::default(), tree(BASE), tree(&mid), tree(BASE)];
        let mut ids: BTreeSet<String> = BTreeSet::new();
        let mut uses: BTreeSet<Link> = BTreeSet::new();
        for w in trees.windows(2) {
            let d = diff(&w[0], &w[1]);
            assert!(!d.truncated);
            for r in &d.removed {
                ids.remove(r);
            }
            for m in &d.moved {
                ids.remove(&m.from);
                ids.insert(m.to.clone());
            }
            ids.extend(d.added.iter().map(|a| a.id.clone()));
            for l in &d.uses_removed {
                uses.remove(l);
            }
            uses.extend(d.uses_added.iter().cloned());
            let want: BTreeSet<String> = w[1].elements.iter().map(|e| e.id.clone()).collect();
            assert_eq!(ids, want);
            let want: BTreeSet<Link> = w[1]
                .relations
                .iter()
                .map(|r| Link {
                    from: r.from.clone(),
                    to: r.to.clone(),
                })
                .collect();
            assert_eq!(uses, want);
        }
    }

    #[test]
    fn past_the_most_entries_the_lists_stop_and_the_counts_stay() {
        let mut d = diff(&Architecture::default(), &tree(BASE));
        cut(&mut d, 2);
        assert!(d.truncated);
        assert_eq!(d.listed(), 2);
        assert_eq!(d.counts.added, 3);
        assert_eq!(d.uses_added.len(), 0);
    }
}
