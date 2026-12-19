//! A request's structural changes (format 61): the links between components it adds, which a
//! person covers with an approval on the root or a ruling of its feature, and the links and
//! parts it changes otherwise. A request holds until every link it adds is covered.

use serde::Deserialize;
use serde_json::json;

use super::arch::{Level, LevelLink, Side, holds};
use super::features::Request;

/// The most links one approval or ruling names.
pub const MAX_EDGES: usize = 20;
/// The longest reason an approval takes, in bytes.
pub const MAX_WHY: usize = 1000;
/// The longest ruling title, in bytes.
const MAX_TITLE: usize = 120;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(default)]
pub struct Link {
    pub from: String,
    pub to: String,
}

/// A link the request adds, and what covers it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AddedLink {
    pub from: String,
    pub to: String,
    pub covered: bool,
    /// The feature's ruling that names it, when one does.
    pub ruling: Option<u32>,
}

impl AddedLink {
    pub fn link(&self) -> Link {
        Link {
            from: self.from.clone(),
            to: self.to.clone(),
        }
    }
}

/// The fold's `StructureView` of a root's request on its current head.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct StructureRow {
    pub head: Option<String>,
    /// The request changed `architecture/` or its changes were cut, and no read on this head
    /// says what that did; or the read was cut.
    pub unknown: bool,
    pub edges: Vec<AddedLink>,
    pub edges_removed: Vec<Link>,
    pub parts: Vec<String>,
    pub named: Vec<String>,
    pub elements: usize,
}

impl StructureRow {
    pub fn uncovered(&self) -> impl Iterator<Item = &AddedLink> {
        self.edges.iter().filter(|e| !e.covered)
    }
}

/// A link written for reading: "app/ui → tracker/http".
pub fn link_text(from: &str, to: &str) -> String {
    format!("{from} \u{2192} {to}")
}

/// What covers a link, or that a person has yet to.
pub fn cover_text(e: &AddedLink) -> String {
    match (e.covered, e.ruling) {
        (true, Some(n)) => format!("Covered by ruling D{n}"),
        (true, None) => "Approved on this item".into(),
        (false, _) => "Needs a person".into(),
    }
}

/// The request's structure in one line, for the panel.
pub fn summary(s: &StructureRow) -> String {
    if s.unknown {
        return "This request changes the architecture files, and what that does to the \
                structure is not read yet. It cannot merge until it is."
            .into();
    }
    let added = s.edges.len();
    let open = s.uncovered().count();
    let mut parts = Vec::new();
    if added > 0 {
        let links = plural(added, "link", "links");
        parts.push(if open == 0 {
            format!("It adds {links} between components, all covered.")
        } else if open == added {
            format!("It adds {links} between components that a person has not approved.")
        } else {
            format!("It adds {links} between components; {open} still need a person.")
        });
    }
    if !s.parts.is_empty() {
        parts.push(format!(
            "It adds, removes or moves {}.",
            plural(
                s.parts.len(),
                "component or container",
                "components or containers"
            )
        ));
    }
    if !s.edges_removed.is_empty() {
        parts.push(format!(
            "It removes {}, which needs no ruling.",
            plural(s.edges_removed.len(), "link", "links")
        ));
    }
    if !s.named.is_empty() {
        parts.push(format!(
            "It changes {} a lane rule names.",
            plural(s.named.len(), "element", "elements")
        ));
    }
    if parts.is_empty() {
        "Its architecture changes stay inside components.".into()
    } else {
        parts.join(" ")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Why the picked links and reason cannot be sent, or None when they can.
pub fn approve_problem(links: &[Link], why: &str) -> Option<&'static str> {
    if links.is_empty() {
        return Some("Tick the links to approve.");
    }
    if links.len() > MAX_EDGES {
        return Some("Approve at most 20 links at once.");
    }
    let why = why.trim();
    if why.is_empty() {
        return Some("Say why these links should exist.");
    }
    if why.len() > MAX_WHY {
        return Some("Keep the reason under 1000 bytes.");
    }
    None
}

/// `POST /v1/work/structure`: a person covers links on one root (`structure_approved`).
pub fn approve_request(item: &str, links: &[Link], why: &str) -> Request {
    Request {
        path: "/v1/work/structure".into(),
        body: json!({
            "item": item,
            "edges": links.iter().map(|l| json!({ "from": l.from, "to": l.to })).collect::<Vec<_>>(),
            "why": why.trim(),
        }),
    }
}

/// The title a ruling on the picked links gets: the one link, or how many.
pub fn ruling_title(links: &[Link]) -> String {
    let t = match links {
        [one] => format!("{} may use {}", one.from, one.to),
        _ => format!("Allow {} new links between components", links.len()),
    };
    let mut cut = t;
    while cut.len() > MAX_TITLE {
        cut.pop();
    }
    cut
}

/// A ruling on feature `feature` that names the picked links, with the reason as its text.
pub fn ruling_request(feature: &str, version: u64, links: &[Link], why: &str) -> Request {
    let mut r =
        super::features::commit_request(feature, &ruling_title(links), why, version, &[], None);
    r.body["edges"] = json!(
        links
            .iter()
            .map(|l| json!({ "from": l.from, "to": l.to }))
            .collect::<Vec<_>>()
    );
    r
}

/// A link an open request adds that no one has covered, with the item that adds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub link: Link,
    pub item: String,
    pub title: String,
}

/// The uncovered links each open root in `repo` adds, by root then link.
pub fn waiting_in<'a>(
    rows: impl IntoIterator<Item = &'a crate::model::ItemRow>,
    repo: &str,
) -> Vec<Waiting> {
    let mut out: Vec<Waiting> = rows
        .into_iter()
        .filter(|r| r.stage != "closed" && r.repo.as_deref() == Some(repo))
        .flat_map(|r| {
            r.structure.iter().flat_map(move |s| {
                s.uncovered().map(move |e| Waiting {
                    link: e.link(),
                    item: r.id.clone(),
                    title: r.title.clone(),
                })
            })
        })
        .collect();
    out.sort_by(|a, b| (&a.item, &a.link).cmp(&(&b.item, &b.link)));
    out
}

/// The box at `level` that holds element `id`, if one does. A box inside the frame wins over
/// a side box, and the deepest box wins.
fn box_for<'a>(level: &'a Level, id: &str) -> Option<&'a str> {
    level
        .parts
        .iter()
        .filter(|p| holds(&p.id, id))
        .max_by_key(|p| (p.side == Side::In, p.id.len()))
        .map(|p| p.id.as_str())
}

/// The waiting links drawn at `level`: each as a link between the two boxes that hold its
/// ends, once per pair of boxes, with the links it stands for. A link whose ends fall in one
/// box, or in no box at this level, is not drawn here.
pub fn drawn_waiting(level: &Level, waiting: &[Waiting]) -> Vec<(LevelLink, Vec<Waiting>)> {
    let mut out: Vec<(LevelLink, Vec<Waiting>)> = Vec::new();
    for w in waiting {
        let (Some(a), Some(b)) = (box_for(level, &w.link.from), box_for(level, &w.link.to)) else {
            continue;
        };
        if a == b {
            continue;
        }
        match out.iter_mut().find(|(l, _)| l.from == a && l.to == b) {
            Some((l, ws)) => {
                if !ws.iter().any(|x| x.link == w.link) {
                    l.count += 1;
                }
                ws.push(w.clone());
            }
            None => out.push((
                LevelLink {
                    from: a.to_owned(),
                    to: b.to_owned(),
                    count: 1,
                    about: Vec::new(),
                    pending: true,
                    planned: false,
                    violates: Vec::new(),
                },
                vec![w.clone()],
            )),
        }
    }
    out
}

/// What a drawn waiting link says when pointed at.
pub fn waiting_title(ws: &[Waiting]) -> String {
    let mut lines = vec!["Needs a ruling:".to_owned()];
    for w in ws.iter().take(5) {
        lines.push(format!(
            "{} in \u{201c}{}\u{201d}",
            link_text(&w.link.from, &w.link.to),
            w.title
        ));
    }
    if ws.len() > 5 {
        lines.push(format!("and {} more", ws.len() - 5));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests;
