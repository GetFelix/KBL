//! The architecture files held against the call graph.
//!
//! `arch check` proves that every path and name in the files still exists;
//! it cannot see code that the files leave out. This reads a repo's call
//! graph (`kbl-callgraph/1`, as `kbl-tool code-index` writes it) and says
//! three things a worker keeps the files current by:
//!
//! - calls that cross from one part to another with no `uses` between them,
//!   at the level the two parts first part ways;
//! - `uses` in the files that no call in the graph backs, where the graph
//!   covers both ends;
//! - files with code in them that only a container, or nothing, holds;
//! - types whose methods other parts call that no file declares, the
//!   interfaces and models a reader would want to find on the map.
//!
//! Each symbol goes to the element its file falls in, and to the declared
//! element of its name when one sits inside that. A file in a Rust module's
//! own directory (`work_fold/tests.rs` beside `work_fold.rs`) belongs to the
//! element that names the module's file.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::place::{descriptors, name_parts};
use super::{Architecture, Element, Kind};
use crate::callgraph::{CallGraph, Node};

/// Most examples kept for each link the files lack.
pub const MAX_EXAMPLES: usize = 3;

/// Calls from one part to another that no `uses` in the files covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unlinked {
    pub from: String,
    pub to: String,
    pub calls: usize,
    /// A few of the calls, as `(caller, callee)` symbol labels.
    pub examples: Vec<(String, String)>,
}

/// A `uses` in the files that no call in the graph backs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unbacked {
    pub from: String,
    pub to: String,
}

/// A file with code that no component, module or declared element holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Undescribed {
    pub file: String,
    /// The element that holds it, if any: a container or the system.
    pub held_by: Option<String>,
    pub symbols: usize,
}

/// A type that other parts call into, which no file declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Undeclared {
    /// The element its file falls in.
    pub part: String,
    pub name: String,
    /// The file it is defined in.
    pub file: String,
    /// Calls into it from other parts.
    pub calls: usize,
    /// How many parts make them.
    pub callers: usize,
}

/// What the call graph says about the files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Calls {
    /// Calls in the graph.
    pub calls: usize,
    /// Calls between two parts, one not holding the other.
    pub between: usize,
    /// Most calls first.
    pub unlinked: Vec<Unlinked>,
    pub unbacked: Vec<Unbacked>,
    /// Most symbols first.
    pub undescribed: Vec<Undescribed>,
    /// Most calls first. Only a hint: a type may be fine left out.
    pub undeclared: Vec<Undeclared>,
    /// Calls between parts that break one of the files' `rules`, whether or
    /// not a `uses` declares them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forbidden: Vec<super::Violation>,
}

impl Calls {
    /// Nothing for a worker to add to the files.
    pub fn agree(&self) -> bool {
        self.unlinked.is_empty() && self.undescribed.is_empty()
    }
}

impl Architecture {
    /// Whether `outer` is `inner` or one of the elements above it.
    fn holds_id(&self, outer: &str, inner: &str) -> bool {
        outer.is_empty() || outer == inner || inner.starts_with(&format!("{outer}/"))
    }

    /// The component, module or container a file falls in: the one whose
    /// path is the file or the deepest directory holding it. A file in a Rust
    /// module's own directory falls in the element that names the module's
    /// file, when that is deeper. Types and methods that name a file are
    /// left to [`Architecture::symbol_owner`].
    fn file_owner(&self, file: &str) -> Option<&Element> {
        let fits = |e: &&Element, f: &str| {
            !e.kind.declared()
                && e.path
                    .as_deref()
                    .is_some_and(|p| p == f || (p.ends_with('/') && f.starts_with(p)))
        };
        let deepest = |f: &str| {
            self.elements.iter().filter(|e| fits(e, f)).max_by_key(|e| {
                (
                    e.path.as_ref().map_or(0, String::len),
                    e.id.matches('/').count(),
                )
            })
        };
        let direct = deepest(file);
        let mut dir = file;
        while let Some((up, _)) = dir.rsplit_once('/') {
            for module in [format!("{up}.rs"), format!("{up}/mod.rs")] {
                if let Some(e) = self
                    .elements
                    .iter()
                    .find(|e| !e.kind.declared() && e.path.as_deref() == Some(module.as_str()))
                    && direct.is_none_or(|d| d.id != e.id && self.holds_id(&d.id, &e.id))
                {
                    return Some(e);
                }
            }
            dir = up;
        }
        direct
    }

    /// The element a symbol defined in `file` goes to: a declared element of
    /// its name that names the file or sits in the file's element, or the
    /// file's element. Where two match, the one under an owner of the
    /// symbol's owner's name wins.
    fn symbol_owner<'a>(
        &'a self,
        in_file: Option<&'a Element>,
        file: &str,
        symbol: &str,
    ) -> Option<&'a Element> {
        let parts = name_parts(symbol);
        let Some(last) = parts.last() else {
            return in_file;
        };
        let owner = parts.len().checked_sub(2).map(|i| parts[i]);
        let inside: Vec<&Element> = self
            .elements
            .iter()
            .filter(|e| e.kind.declared())
            .filter(|e| {
                e.path.as_deref() == Some(file)
                    || in_file.is_some_and(|f| f.id != e.id && self.holds_id(&f.id, &e.id))
            })
            .filter(|e| name_parts(e.symbol.as_deref().unwrap_or(&e.name)).last() == Some(last))
            .collect();
        let under_owner = |e: &&Element| {
            owner.is_some_and(|o| {
                e.parent
                    .as_deref()
                    .and_then(|p| self.get(p))
                    .is_some_and(|p| p.name == o)
            })
        };
        let pick = inside
            .iter()
            .copied()
            .find(|e| under_owner(e) && e.path.as_deref() == Some(file))
            .or_else(|| inside.iter().copied().find(under_owner))
            .or_else(|| {
                inside
                    .iter()
                    .copied()
                    .find(|e| e.path.as_deref() == Some(file))
            })
            .or_else(|| inside.first().copied());
        pick.or(in_file)
    }

    /// Whether a declared element named `name` sits in `part` or names `file`.
    fn declares_type(&self, part: &str, file: &str, name: &str) -> bool {
        self.elements.iter().any(|e| {
            e.kind.declared()
                && name_parts(e.symbol.as_deref().unwrap_or(&e.name)).last() == Some(&name)
                && (e.path.as_deref() == Some(file) || self.holds_id(part, &e.id))
        })
    }

    /// The two elements just under the innermost element holding both, or
    /// None when one holds the other.
    fn parting(&self, a: &str, b: &str) -> Option<(String, String)> {
        if self.holds_id(a, b) || self.holds_id(b, a) {
            return None;
        }
        let ta = self.trail(a);
        let tb = self.trail(b);
        let shared = ta.iter().zip(&tb).take_while(|(x, y)| x.id == y.id).count();
        Some((ta.get(shared)?.id.clone(), tb.get(shared)?.id.clone()))
    }

    /// Whether a `uses` in the files covers a call from `a` to `b`: one whose
    /// ends each hold, or sit inside, the call's ends, below the level where
    /// the two part ways.
    fn covered(&self, a: &str, b: &str, top: &(String, String)) -> bool {
        let near = |end: &str, call: &str, floor: &str| {
            (self.holds_id(end, call) || self.holds_id(call, end)) && self.holds_id(floor, end)
        };
        // A planned use is not built yet, so it covers no call.
        self.relations
            .iter()
            .filter(|r| !r.planned)
            .any(|r| near(&r.from, a, &top.0) && near(&r.to, b, &top.1))
    }

    /// The files held against `graph`.
    pub fn calls(&self, graph: &CallGraph) -> Calls {
        let mut by_file: BTreeMap<&str, Option<&Element>> = BTreeMap::new();
        for n in &graph.nodes {
            by_file
                .entry(n.file.as_str())
                .or_insert_with(|| self.file_owner(&n.file));
        }
        let owner: Vec<Option<&Element>> = graph
            .nodes
            .iter()
            .map(|n| self.symbol_owner(by_file[n.file.as_str()], &n.file, &n.symbol))
            .collect();

        let mut out = Calls {
            calls: graph.edges.len(),
            ..Calls::default()
        };
        let mut unlinked: BTreeMap<(String, String), Unlinked> = BTreeMap::new();
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        type Reach = (usize, BTreeSet<String>);
        let mut undeclared: BTreeMap<(String, String, String), Reach> = BTreeMap::new();
        for &(caller, callee) in &graph.edges {
            // A test reaching across parts says nothing about the design.
            if test_symbol(&graph.nodes[caller as usize]) {
                continue;
            }
            let (Some(a), Some(b)) = (owner[caller as usize], owner[callee as usize]) else {
                continue;
            };
            let Some(top) = self.parting(&a.id, &b.id) else {
                continue;
            };
            // Calls among one component's own types and functions are its
            // business; the files link parts.
            if [&top.0, &top.1]
                .iter()
                .any(|id| self.get(id).is_some_and(|e| e.kind.declared()))
            {
                continue;
            }
            out.between += 1;
            seen.insert((a.id.clone(), b.id.clone()));
            if !b.kind.declared() {
                let callee = &graph.nodes[callee as usize];
                if let Some(name) =
                    type_of(&callee.symbol).filter(|n| !self.declares_type(&b.id, &callee.file, n))
                {
                    let (calls, callers) = undeclared
                        .entry((b.id.clone(), name.to_owned(), callee.file.clone()))
                        .or_default();
                    *calls += 1;
                    callers.insert(top.0.clone());
                }
            }
            if self.covered(&a.id, &b.id, &top) {
                continue;
            }
            let u = unlinked.entry(top.clone()).or_insert_with(|| Unlinked {
                from: top.0.clone(),
                to: top.1.clone(),
                calls: 0,
                examples: Vec::new(),
            });
            u.calls += 1;
            if u.examples.len() < MAX_EXAMPLES {
                let label = |i: u32| {
                    descriptors(&graph.nodes[i as usize].symbol)
                        .trim_end_matches('.')
                        .to_owned()
                };
                u.examples.push((label(caller), label(callee)));
            }
        }
        out.forbidden = self.violations(seen.iter().map(|(a, b)| (a.as_str(), b.as_str())));
        out.unlinked = unlinked.into_values().collect();
        out.unlinked.sort_by(|x, y| {
            y.calls
                .cmp(&x.calls)
                .then_with(|| (&x.from, &x.to).cmp(&(&y.from, &y.to)))
        });

        // A `uses` is backed when some call runs between what each end holds
        // or sits in. It is only judged when the graph has code under both.
        let indexed: BTreeSet<&str> = owner.iter().flatten().map(|e| e.id.as_str()).collect();
        let has_code = |id: &str| indexed.iter().any(|i| self.holds_id(id, i));
        for r in self.relations.iter().filter(|r| !r.planned) {
            if !has_code(&r.from) || !has_code(&r.to) {
                continue;
            }
            let backed = seen.iter().any(|(a, b)| {
                (self.holds_id(&r.from, a) || self.holds_id(a, &r.from))
                    && (self.holds_id(&r.to, b) || self.holds_id(b, &r.to))
            });
            if !backed {
                out.unbacked.push(Unbacked {
                    from: r.from.clone(),
                    to: r.to.clone(),
                });
            }
        }

        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for n in &graph.nodes {
            *count.entry(n.file.as_str()).or_default() += 1;
        }
        for (file, e) in &by_file {
            // A crate's root file is the container's own.
            let root = e.is_some_and(|e| e.kind == Kind::Container)
                && (file.ends_with("/src/lib.rs") || file.ends_with("/src/main.rs"));
            if test_file(file)
                || root
                || e.is_some_and(|e| !matches!(e.kind, Kind::System | Kind::Container))
            {
                continue;
            }
            out.undescribed.push(Undescribed {
                file: (*file).to_owned(),
                held_by: e.map(|e| e.id.clone()),
                symbols: count[file],
            });
        }
        out.undescribed
            .sort_by(|x, y| y.symbols.cmp(&x.symbols).then_with(|| x.file.cmp(&y.file)));

        out.undeclared = undeclared
            .into_iter()
            .map(|((part, name, file), (calls, callers))| Undeclared {
                part,
                name,
                file,
                calls,
                callers: callers.len(),
            })
            .collect();
        out.undeclared.sort_by(|x, y| {
            (y.callers, y.calls)
                .cmp(&(x.callers, x.calls))
                .then_with(|| (&x.part, &x.name).cmp(&(&y.part, &y.name)))
        });
        out
    }
}

/// The type a method symbol is on: `State` for `work_fold/State#apply().` or
/// `` impl#[`State<B>`][Display]fmt(). ``; None for a free function.
fn type_of(symbol: &str) -> Option<&str> {
    let d = descriptors(symbol);
    if !d.contains('#') {
        return None;
    }
    let parts = name_parts(symbol);
    let name = *parts.get(parts.len().checked_sub(2)?)?;
    name.starts_with(char::is_uppercase).then_some(name)
}

/// A symbol defined in a test file or a `tests` module.
fn test_symbol(n: &Node) -> bool {
    test_file(&n.file)
        || descriptors(&n.symbol)
            .split(['/', '#'])
            .any(|p| p == "tests")
}

/// A test, bench or example file, which the files need not describe.
fn test_file(file: &str) -> bool {
    file.split('/').any(|seg| {
        matches!(
            seg,
            "tests" | "benches" | "examples" | "tests.rs" | "testing.rs"
        )
    })
}

#[cfg(test)]
mod tests;
