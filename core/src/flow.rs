//! Mermaid flow docs as KBL reads them (docs/design/spec-editor.md#flowcharts).
//!
//! Two bounded readers, and neither is Mermaid. [`bindings`] reads the
//! `%% kbl A -> docs/orders.openapi.yaml#GET /orders` comment lines that bind a
//! step to a doc and a section. The summary ingest writes in a `doc_read` for a
//! `flow` doc is built from it ([`crate::doc_read::summarize`]), and the
//! editor's preview runs the same function on an unsaved text, so the two read
//! the same bindings.
//!
//! [`diagram`] reads enough of a `flowchart`, `graph` or `sequenceDiagram` for
//! the list form: node ids, labels as plain text, edges, participants,
//! messages and notes. It names the features KBL does not run (`click`,
//! `%%{init}`, configuration in front matter, HTML in a label, links on a
//! participant and other diagram types), so the page shows the source instead
//! of guessing. It is not a validator: a line it cannot read is listed by
//! number and the rest is still read. Nothing here draws, fetches or runs
//! anything, and a label is only ever text.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::doc_read::{FlowNode, MAX_DOC_BYTES, MAX_FLOW_NODES, MAX_NAME};
use crate::work::{MAX_DOC_FIELD, MAX_SECTION};

/// Most nodes, or participants, a diagram is read to. Past it the diagram is
/// too large, and the page shows its source.
pub const MAX_DIAGRAM_NODES: usize = 200;
/// Most edges, or messages, a diagram is read to.
pub const MAX_DIAGRAM_EDGES: usize = 1000;
/// Most notes of a sequence diagram listed.
pub const MAX_NOTES: usize = 200;
/// Longest label kept, in bytes. A longer one is cut at a character.
pub const MAX_LABEL: usize = 256;
/// Most problems and unread lines listed.
pub const MAX_PROBLEMS: usize = 50;

/// A line that a reader could not take, from 1, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

/// The `%% kbl` bindings of a flow doc and the lines that look like one but
/// do not read as one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Bindings {
    /// At most [`MAX_FLOW_NODES`], in the order of the text, one per step.
    pub nodes: Vec<FlowNode>,
    pub problems: Vec<Problem>,
}

fn push_problem(out: &mut Vec<Problem>, line: usize, message: impl Into<String>) {
    if out.len() < MAX_PROBLEMS {
        out.push(Problem {
            line,
            message: message.into(),
        });
    }
}

/// The bindings of `text`: each line that is `%% kbl <step> -> <path>` with an
/// optional `#<section>`. A binding line that does not read is a problem and
/// binds nothing; a second binding of one step is a problem and the first
/// counts; past [`MAX_FLOW_NODES`] the rest are left out with one problem, as
/// other summaries keep their first entries.
pub fn bindings(text: &str) -> Bindings {
    scan(text).0
}

/// [`bindings`], with the line of each binding kept.
fn scan(text: &str) -> (Bindings, Vec<usize>) {
    let mut out = Bindings::default();
    let mut lines = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut over = false;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let Some(rest) = binding_line(line) else {
            continue;
        };
        match binding(rest) {
            Err(why) => push_problem(&mut out.problems, n, why),
            Ok(node) if seen.contains(&node.id) => push_problem(
                &mut out.problems,
                n,
                format!("Step {} is bound twice. The first binding counts.", node.id),
            ),
            Ok(_) if out.nodes.len() == MAX_FLOW_NODES => {
                if !over {
                    over = true;
                    push_problem(
                        &mut out.problems,
                        n,
                        format!(
                            "More than {MAX_FLOW_NODES} steps are bound. Only the first {MAX_FLOW_NODES} count."
                        ),
                    );
                }
            }
            Ok(node) => {
                seen.insert(node.id.clone());
                out.nodes.push(node);
                lines.push(n);
            }
        }
    }
    (out, lines)
}

/// What follows `%% kbl` on a comment line, or None for any other line. `kbl`
/// is a word of its own, so `%% kbls` is a plain comment.
fn binding_line(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("%%")?;
    if rest.starts_with('{') {
        return None;
    }
    let rest = rest.trim_start().strip_prefix("kbl")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim())
}

const SHAPE: &str = "A binding reads `%% kbl <step> -> <path in the repo>`, with an optional `#<section>` after the path.";

fn binding(rest: &str) -> Result<FlowNode, String> {
    let (id, target) = rest.split_once("->").ok_or(SHAPE)?;
    let id = id.trim();
    if id.is_empty() {
        return Err(SHAPE.into());
    }
    if id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!(
            "The step id {id:?} has a space in it. Bind the node's id, not its label."
        ));
    }
    if id.len() > MAX_NAME {
        return Err(format!("A step id is at most {MAX_NAME} bytes."));
    }
    let (path, section) = match target.split_once('#') {
        Some((p, s)) => (p.trim(), Some(s.trim()).filter(|s| !s.is_empty())),
        None => (target.trim(), None),
    };
    if path.is_empty() {
        return Err(SHAPE.into());
    }
    let plain = !path.starts_with('/')
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..");
    if !plain {
        return Err(format!(
            "{path:?} is not a path in the repo. Write it from the repo's root, with no `..`, `.` or leading `/`."
        ));
    }
    if path.len() > MAX_DOC_FIELD {
        return Err(format!("A path is at most {MAX_DOC_FIELD} bytes."));
    }
    if let Some(s) = section
        && (s.len() > MAX_SECTION || s.chars().any(char::is_control))
    {
        return Err(format!(
            "A section is at most {MAX_SECTION} bytes of plain text."
        ));
    }
    Ok(FlowNode {
        id: id.to_owned(),
        doc: path.to_owned(),
        section: section.map(str::to_owned),
    })
}

/// What kind of diagram a flow doc holds, by its first line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// `flowchart` or `graph`.
    Flowchart,
    /// `sequenceDiagram`.
    Sequence,
    /// Any other diagram type, which KBL does not read.
    Other,
    /// No diagram: the text is empty, or holds only comments.
    Empty,
}

/// A feature of the file that KBL does not run, so the page shows the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// A `click` line: a link or a script on a node.
    Click,
    /// A `%%{init: ...}%%` directive.
    Init,
    /// Configuration in the file's front matter.
    Config,
    /// HTML in a label.
    Html,
    /// `link`, `links`, `properties` or `details` on a sequence participant.
    Link,
    /// A diagram type other than `flowchart`, `graph` and `sequenceDiagram`.
    DiagramType,
}

/// One use of a feature KBL does not run, at its first line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unsupported {
    pub feature: Feature,
    pub line: usize,
}

/// A node of a flowchart, or a participant of a sequence diagram. The label
/// is text: what the file writes between the shape's brackets, its quotes
/// taken off, or the id when it has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub line: usize,
}

/// An edge of a flowchart, or a message of a sequence diagram, with its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub line: usize,
}

/// A note of a sequence diagram, over the participants it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    pub over: Vec<String>,
    pub text: String,
    pub line: usize,
}

/// A diagram as the list form shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagram {
    pub kind: Kind,
    /// The diagram's first word as written (`flowchart`, `graph`,
    /// `sequenceDiagram`, `classDiagram`, ...), or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub keyword: String,
    /// A flowchart's direction (`TD`, `LR`, ...), if it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub notes: Vec<Note>,
    /// What the file uses that KBL does not run, one entry per feature.
    pub unsupported: Vec<Unsupported>,
    /// Lines that were not read, at most [`MAX_PROBLEMS`].
    pub unread: Vec<usize>,
    /// Over 256 KiB, [`MAX_DIAGRAM_NODES`] nodes or [`MAX_DIAGRAM_EDGES`]
    /// edges. Reading stopped there.
    pub too_large: bool,
}

/// A flow doc's diagram, its bindings and what is wrong with them: what the
/// editor's preview shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowRead {
    pub diagram: Diagram,
    pub bindings: Vec<FlowNode>,
    pub problems: Vec<Problem>,
}

/// Reads a flow doc's text for the list form: its diagram, its bindings, and
/// the binding problems, including a step bound to a node the diagram does
/// not have (said only for a diagram KBL reads whole).
pub fn read(text: &str) -> FlowRead {
    let diagram = diagram(text);
    let (b, at) = if text.len() > MAX_DOC_BYTES {
        (Bindings::default(), Vec::new())
    } else {
        scan(text)
    };
    let mut problems = b.problems;
    let whole = matches!(diagram.kind, Kind::Flowchart | Kind::Sequence)
        && !diagram.too_large
        && diagram.unsupported.is_empty();
    if whole {
        let ids: BTreeSet<&str> = diagram.nodes.iter().map(|n| n.id.as_str()).collect();
        for (node, line) in b.nodes.iter().zip(at) {
            if !ids.contains(node.id.as_str()) {
                push_problem(
                    &mut problems,
                    line,
                    format!(
                        "Step {} is bound, but the diagram has no node {}.",
                        node.id, node.id
                    ),
                );
            }
        }
        problems.sort_by_key(|p| p.line);
    }
    FlowRead {
        diagram,
        bindings: b.nodes,
        problems,
    }
}

// ---- the diagram ----------------------------------------------------------

struct Reader {
    d: Diagram,
    /// Labels changed on the line being read, to put back if it does not read.
    relabelled: Vec<(usize, String)>,
    /// Subgraph ids, which are not nodes even when an edge names them.
    groups: BTreeSet<String>,
}

impl Reader {
    fn flag(&mut self, feature: Feature, line: usize) {
        if !self.d.unsupported.iter().any(|u| u.feature == feature) {
            self.d.unsupported.push(Unsupported { feature, line });
        }
    }

    fn unread(&mut self, line: usize) {
        if self.d.unread.len() < MAX_PROBLEMS && self.d.unread.last() != Some(&line) {
            self.d.unread.push(line);
        }
    }

    /// Text for a label: trimmed, quotes and Markdown backticks taken off, cut
    /// to [`MAX_LABEL`]. HTML in it is flagged, and it stays text.
    fn label(&mut self, raw: &str, line: usize) -> String {
        let mut t = raw.trim();
        if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
            t = t[1..t.len() - 1].trim();
        }
        if t.len() >= 2 && t.starts_with('`') && t.ends_with('`') {
            t = t[1..t.len() - 1].trim();
        }
        if html(t) {
            self.flag(Feature::Html, line);
        }
        cut(t, MAX_LABEL).to_owned()
    }

    /// Adds or relabels node `id`. False once the diagram is over its cap.
    fn node(&mut self, id: &str, label: Option<String>, line: usize) -> bool {
        if let Some(i) = self.d.nodes.iter().position(|n| n.id == id) {
            // Mermaid draws the last text a node is given.
            if let Some(l) = label {
                let old = std::mem::replace(&mut self.d.nodes[i].label, l);
                self.relabelled.push((i, old));
            }
            return true;
        }
        if self.d.nodes.len() == MAX_DIAGRAM_NODES {
            self.d.too_large = true;
            return false;
        }
        self.d.nodes.push(Node {
            id: id.to_owned(),
            label: label.unwrap_or_else(|| id.to_owned()),
            line,
        });
        true
    }

    fn edge(&mut self, from: &str, to: &str, label: &str, line: usize) -> bool {
        if self.d.edges.len() == MAX_DIAGRAM_EDGES {
            self.d.too_large = true;
            return false;
        }
        self.d.edges.push(Edge {
            from: from.to_owned(),
            to: to.to_owned(),
            label: label.to_owned(),
            line,
        });
        true
    }
}

/// Whether text holds what reads as an HTML tag, an entity aside.
fn html(t: &str) -> bool {
    let b = t.as_bytes();
    b.windows(2)
        .any(|w| w[0] == b'<' && (w[1].is_ascii_alphabetic() || w[1] == b'/' || w[1] == b'!'))
}

/// `s` cut to at most `max` bytes at a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Reads a flow doc's diagram for the list form. Bounded: a text over 256 KiB
/// is not read, and reading stops at [`MAX_DIAGRAM_NODES`] nodes or
/// [`MAX_DIAGRAM_EDGES`] edges with `too_large` set.
pub fn diagram(text: &str) -> Diagram {
    let mut r = Reader {
        d: Diagram {
            kind: Kind::Empty,
            keyword: String::new(),
            direction: None,
            nodes: Vec::new(),
            edges: Vec::new(),
            notes: Vec::new(),
            unsupported: Vec::new(),
            unread: Vec::new(),
            too_large: false,
        },
        relabelled: Vec::new(),
        groups: BTreeSet::new(),
    };
    if text.len() > MAX_DOC_BYTES {
        r.d.too_large = true;
        return r.d;
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    // Front matter: a title is harmless, configuration is not run.
    if lines.first().is_some_and(|l| l.trim_end() == "---") {
        i = 1;
        while i < lines.len() && lines[i].trim_end() != "---" {
            if lines[i].trim_start().starts_with("config") {
                r.flag(Feature::Config, i + 1);
            }
            i += 1;
        }
        i += 1;
    }
    // The first line that is not blank or a comment names the diagram.
    while i < lines.len() {
        let t = lines[i].trim();
        let n = i + 1;
        i += 1;
        if t.is_empty() {
            continue;
        }
        if t.starts_with("%%{") {
            r.flag(Feature::Init, n);
            continue;
        }
        if t.starts_with("%%") {
            continue;
        }
        let (head, after) = t.split_once(';').unwrap_or((t, ""));
        let mut words = head.split_whitespace();
        let keyword = words.next().unwrap_or_default();
        r.d.keyword = cut(keyword, MAX_NAME).to_owned();
        match keyword {
            "flowchart" | "graph" | "flowchart-elk" => {
                r.d.kind = Kind::Flowchart;
                r.d.direction = words
                    .next()
                    .filter(|w| matches!(*w, "TB" | "TD" | "BT" | "RL" | "LR"))
                    .map(str::to_owned);
                if !after.trim().is_empty() {
                    flow_line(&mut r, after.trim(), n);
                }
            }
            "sequenceDiagram" => r.d.kind = Kind::Sequence,
            _ => {
                r.d.kind = Kind::Other;
                r.flag(Feature::DiagramType, n);
                return r.d;
            }
        }
        break;
    }
    let mut skip_block = false;
    while i < lines.len() && !r.d.too_large {
        let t = lines[i].trim();
        let n = i + 1;
        i += 1;
        if skip_block {
            // A multi-line `accDescr { ... }` is text for screen readers, not the diagram.
            skip_block = !t.contains('}');
            continue;
        }
        if t.is_empty() {
            continue;
        }
        if t.starts_with("%%{") {
            r.flag(Feature::Init, n);
            continue;
        }
        if t.starts_with("%%") {
            continue;
        }
        if t.starts_with("accDescr") && t.contains('{') && !t.contains('}') {
            skip_block = true;
            continue;
        }
        match r.d.kind {
            Kind::Flowchart => flow_line(&mut r, t, n),
            Kind::Sequence => sequence_line(&mut r, t, n),
            Kind::Other | Kind::Empty => {}
        }
    }
    let groups = std::mem::take(&mut r.groups);
    r.d.nodes.retain(|n| !groups.contains(&n.id));
    r.d
}

// ---- flowcharts -------------------------------------------------------------

/// What follows `word` at the start of `t`, when `word` is the whole first word.
fn starts_word<'a>(t: &'a str, word: &str) -> Option<&'a str> {
    let rest = t.strip_prefix(word)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest)
}

fn flow_line(r: &mut Reader, t: &str, n: usize) {
    let first = t
        .split(|c: char| c.is_whitespace() || c == ':')
        .next()
        .unwrap_or_default();
    if first == "click" {
        return r.flag(Feature::Click, n);
    }
    if let Some(rest) = starts_word(t, "subgraph") {
        let rest = rest.trim();
        let id_end = rest
            .find(|c: char| c.is_whitespace() || c == '[' || c == '"')
            .unwrap_or(rest.len());
        let (id, label) = rest.split_at(id_end);
        if !id.is_empty() {
            r.groups.insert(id.to_owned());
        }
        let _ = r.label(
            label.trim().trim_start_matches('[').trim_end_matches(']'),
            n,
        );
        return;
    }
    // Styling and accessible text: the list form shows neither, and neither is a node.
    let styling = [
        "end",
        "direction",
        "classDef",
        "class",
        "style",
        "linkStyle",
        "accTitle",
        "accDescr",
        "title",
    ];
    if styling.contains(&first) {
        return;
    }
    let s: Vec<char> = t.chars().collect();
    let mut p = 0;
    // A line that does not read adds nothing, so what it added is taken back.
    let (nodes, edges) = (r.d.nodes.len(), r.d.edges.len());
    r.relabelled.clear();
    while p < s.len() {
        match statement(r, &s, p, n) {
            Some(next) => p = next,
            None => {
                r.d.nodes.truncate(nodes);
                r.d.edges.truncate(edges);
                for (i, old) in std::mem::take(&mut r.relabelled).into_iter().rev() {
                    if let Some(node) = r.d.nodes.get_mut(i) {
                        node.label = old;
                    }
                }
                r.unread(n);
                return;
            }
        }
        if r.d.too_large {
            return;
        }
    }
}

fn skip_ws(s: &[char], mut p: usize) -> usize {
    while p < s.len() && s[p].is_whitespace() {
        p += 1;
    }
    p
}

fn id_char(s: &[char], p: usize) -> bool {
    let c = s[p];
    if c.is_alphanumeric() || c == '_' {
        return true;
    }
    let next = s.get(p + 1).copied();
    let next_id = next.is_some_and(|x| x.is_alphanumeric() || x == '_');
    // A hyphen or a dot inside an id, never the start of a link.
    (c == '-' || c == '.') && next_id
}

/// One statement, `A[x] & B --> C -- y --> D`, from `p`: where the next one
/// starts, or None when it does not read.
fn statement(r: &mut Reader, s: &[char], p: usize, n: usize) -> Option<usize> {
    let mut p = skip_ws(s, p);
    if p < s.len() && s[p] == ';' {
        return Some(p + 1);
    }
    let mut prev: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    loop {
        let (group, next) = group(r, s, p, n)?;
        if let Some(label) = pending.take() {
            for a in &prev {
                for b in &group {
                    if !r.edge(a, b, &label, n) {
                        return Some(s.len());
                    }
                }
            }
        }
        p = skip_ws(s, next);
        if p >= s.len() {
            return Some(p);
        }
        if s[p] == ';' {
            return Some(p + 1);
        }
        let (label, next) = link(r, s, p, n)?;
        pending = Some(label);
        prev = group;
        p = skip_ws(s, next);
    }
}

/// `A & B[x]`: the ids of one or more nodes joined by `&`.
fn group(r: &mut Reader, s: &[char], p: usize, n: usize) -> Option<(Vec<String>, usize)> {
    let mut out = Vec::new();
    let mut p = p;
    loop {
        p = skip_ws(s, p);
        let (id, next) = node_ref(r, s, p, n)?;
        out.push(id);
        let q = skip_ws(s, next);
        if q < s.len() && s[q] == '&' {
            p = q + 1;
            continue;
        }
        return Some((out, next));
    }
}

const SHAPES: [(&str, &[&str]); 12] = [
    ("(((", &[")))"]),
    ("([", &["])"]),
    ("((", &["))"]),
    ("[[", &["]]"]),
    ("[(", &[")]"]),
    ("[/", &["/]", "\\]"]),
    ("[\\", &["\\]", "/]"]),
    ("{{", &["}}"]),
    ("[", &["]"]),
    ("(", &[")"]),
    ("{", &["}"]),
    (">", &["]"]),
];

fn at(s: &[char], p: usize, word: &str) -> bool {
    (p..).zip(word.chars()).all(|(q, c)| s.get(q) == Some(&c))
}

fn text(s: &[char], from: usize, to: usize) -> String {
    s[from..to].iter().collect()
}

/// `:::className` after a node, which only styles it.
fn skip_class(s: &[char], mut p: usize) -> usize {
    if at(s, p, ":::") {
        p += 3;
        while p < s.len() && (s[p].is_alphanumeric() || s[p] == '_' || s[p] == '-') {
            p += 1;
        }
    }
    p
}

/// One node: its id, with an optional shape and label, which is recorded.
fn node_ref(r: &mut Reader, s: &[char], p: usize, n: usize) -> Option<(String, usize)> {
    let start = p;
    let mut p = p;
    while p < s.len() && id_char(s, p) {
        p += 1;
    }
    if p == start {
        return None;
    }
    let id = text(s, start, p);
    p = skip_class(s, p);
    let mut label = None;
    if at(s, p, "@{") {
        // The newer shape syntax: `A@{ shape: rect, label: "text" }`.
        let close = (p..s.len()).find(|&q| s[q] == '}')?;
        let body = text(s, p + 2, close);
        if let Some(i) = body.find("label:") {
            let v = body[i + "label:".len()..].trim_start();
            let v = if let Some(q) = v.strip_prefix('"') {
                q.split('"').next().unwrap_or_default()
            } else {
                v.split([',', '}']).next().unwrap_or_default()
            };
            label = Some(r.label(v, n));
        }
        p = close + 1;
    } else if let Some((open, closers)) = SHAPES.iter().find(|(o, _)| at(s, p, o)) {
        let inner = p + open.chars().count();
        let q = skip_ws(s, inner);
        let (raw, end) = if s.get(q) == Some(&'"') {
            let close = (q + 1..s.len()).find(|&x| s[x] == '"')?;
            let after = skip_ws(s, close + 1);
            let c = closers.iter().find(|c| at(s, after, c))?;
            (text(s, q, close + 1), after + c.chars().count())
        } else {
            let (x, c) = (inner..s.len())
                .find_map(|x| closers.iter().find(|c| at(s, x, c)).map(|c| (x, c)))?;
            (text(s, inner, x), x + c.chars().count())
        };
        label = Some(r.label(&raw, n));
        p = end;
    }
    p = skip_class(s, p);
    if !r.node(&id, label, n) {
        return Some((id, s.len()));
    }
    Some((id, p))
}

fn link_char(c: char) -> bool {
    matches!(c, '-' | '=' | '.' | '~')
}

/// One link from `p`, `-->`, `-. x .->`, `==>|x|` and the like, with its
/// text: where the next node starts, or None when no link is there.
fn link(r: &mut Reader, s: &[char], p: usize, n: usize) -> Option<(String, usize)> {
    let mut p = p;
    // An edge id, `e1@-->`, names the edge and is not a node.
    let mut q = p;
    while q < s.len() && (s[q].is_alphanumeric() || s[q] == '_') {
        q += 1;
    }
    if q > p
        && s.get(q) == Some(&'@')
        && s.get(q + 1)
            .is_some_and(|c| link_char(*c) || matches!(c, '<' | 'o' | 'x'))
    {
        p = q + 1;
    }
    let start = p;
    if p < s.len() && matches!(s[p], '<' | 'o' | 'x') && s.get(p + 1).is_some_and(|c| link_char(*c))
    {
        p += 1;
    }
    let run = p;
    while p < s.len() && link_char(s[p]) {
        p += 1;
    }
    let body = text(s, run, p);
    if body.chars().count() < 2 || !body.chars().any(|c| matches!(c, '-' | '=' | '~')) {
        return None;
    }
    let mut head = false;
    if p < s.len() && matches!(s[p], '>' | 'o' | 'x') {
        head = true;
        p += 1;
    }
    let mut label = String::new();
    if !head && matches!(body.as_str(), "--" | "==" | "-.") && p - start == 2 {
        // `A -- text --> B`: the text runs to the link that closes it.
        let from = p;
        let close = (from..s.len()).find(|&x| {
            link_char(s[x])
                && s.get(x + 1).is_some_and(|c| link_char(*c))
                && (x == from || !link_char(s[x - 1]))
        })?;
        label = r.label(&text(s, from, close), n);
        p = close;
        while p < s.len() && link_char(s[p]) {
            p += 1;
        }
        if p < s.len() && matches!(s[p], '>' | 'o' | 'x') {
            p += 1;
        }
    }
    let after = skip_ws(s, p);
    if after < s.len() && s[after] == '|' {
        let close = (after + 1..s.len()).find(|&x| s[x] == '|')?;
        label = r.label(&text(s, after + 1, close), n);
        p = close + 1;
    }
    Some((label, p))
}

// ---- sequence diagrams --------------------------------------------------------

const ARROWS: [&str; 10] = [
    "<<-->>", "<<->>", "-->>", "->>", "--x", "--)", "-->", "-x", "-)", "->",
];

fn sequence_line(r: &mut Reader, t: &str, n: usize) {
    let lower = t.to_ascii_lowercase();
    let word = lower.split_whitespace().next().unwrap_or_default();
    let word = word.split(':').next().unwrap_or_default();
    match word {
        "link" | "links" | "properties" | "details" => return r.flag(Feature::Link, n),
        "participant" | "actor" | "create" => {
            let rest = t
                .split_once(char::is_whitespace)
                .map_or("", |(_, r)| r)
                .trim();
            let rest = if word == "create" {
                let mut it = rest.splitn(2, char::is_whitespace);
                match it.next() {
                    Some("participant" | "actor") => it.next().unwrap_or_default().trim(),
                    _ => return r.unread(n),
                }
            } else {
                rest
            };
            // `participant A@{ "type": "database" }` sets a shape, which is not text.
            let rest = rest.split("@{").next().unwrap_or_default().trim();
            let (id, label) = match rest.split_once(" as ") {
                Some((id, l)) => (id.trim(), Some(r.label(l, n))),
                None => (rest, None),
            };
            if id.is_empty() || id.len() > MAX_NAME {
                return r.unread(n);
            }
            r.node(id, label, n);
            return;
        }
        "note" => return note(r, t, n),
        "destroy" | "activate" | "deactivate" | "loop" | "alt" | "else" | "opt" | "par"
        | "par_over" | "and" | "critical" | "option" | "break" | "rect" | "end" | "box"
        | "autonumber" | "title" | "acctitle" | "accdescr" => return,
        _ => {}
    }
    message(r, t, n);
}

fn note(r: &mut Reader, t: &str, n: usize) {
    let Some((head, body)) = t.split_once(':') else {
        return r.unread(n);
    };
    let words: Vec<&str> = head.split_whitespace().skip(1).collect();
    let names = match words.as_slice() {
        ["left" | "right", "of", rest @ ..] | ["over", rest @ ..] => rest.join(" "),
        _ => return r.unread(n),
    };
    let over: Vec<String> = names
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect();
    if over.is_empty() {
        return r.unread(n);
    }
    for o in &over {
        if !r.node(o, None, n) {
            return;
        }
    }
    let text = r.label(body, n);
    if r.d.notes.len() < MAX_NOTES {
        r.d.notes.push(Note {
            over,
            text,
            line: n,
        });
    }
}

fn message(r: &mut Reader, t: &str, n: usize) {
    let Some(i) = t.find(['-', '<']) else {
        return r.unread(n);
    };
    let Some(arrow) = ARROWS.iter().find(|a| t[i..].starts_with(*a)) else {
        return r.unread(n);
    };
    let from = t[..i].trim();
    let rest = t[i + arrow.len()..].trim_start_matches(['+', '-']);
    let (to, body) = rest.split_once(':').unwrap_or((rest, ""));
    let to = to.trim();
    let bad = |x: &str| x.is_empty() || x.len() > MAX_NAME || x.contains(['+', '<', '>', ',', ';']);
    if bad(from) || bad(to) {
        return r.unread(n);
    }
    if !r.node(from, None, n) || !r.node(to, None, n) {
        return;
    }
    let label = r.label(body, n);
    r.edge(from, to, &label, n);
}

#[cfg(test)]
mod tests;
