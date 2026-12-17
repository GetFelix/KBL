//! What a doc's file says, as a bounded summary (docs/design/spec-editor.md).
//!
//! One pure function, [`summarize`], turns a file's bytes into the summary
//! that goes on the log in a `doc_read`. Ingest calls it to write the record
//! and the dashboard calls it through wasm to preview an unsaved edit, so the
//! two cannot disagree. It reads no file, fetches no URL and follows no
//! reference outside the document it was given.
//!
//! The input is untrusted, so every limit is checked while parsing and a file
//! over one is refused with a code, never cut: [`MAX_DOC_BYTES`] bytes,
//! nesting of [`MAX_DOC_DEPTH`], [`MAX_DOC_NODES`] nodes. A YAML alias is not
//! expanded, which keeps a billion-laughs file the size it is.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use yaml_rust2::parser::{Event, Parser};

use crate::work::{DocKind, MAX_DOC_FIELD, MAX_SECTION};

/// Largest file read, in bytes.
pub const MAX_DOC_BYTES: usize = 256 * 1024;
/// Deepest nesting of a parsed file.
pub const MAX_DOC_DEPTH: usize = 64;
/// Most nodes (scalars, lists and maps) a parsed file may have.
pub const MAX_DOC_NODES: usize = 50_000;
/// Most steps one summary may spend walking a parsed file, references followed.
const MAX_WORK: usize = 500_000;
/// Most in-document references followed in a chain.
pub const MAX_REF_HOPS: usize = 8;
/// Most operations in an `api` summary.
pub const MAX_OPS: usize = 200;
/// Most references on one side of an operation.
pub const MAX_OP_REFS: usize = 8;
/// Longest operation key, definition name or heading slug, in bytes.
pub const MAX_NAME: usize = 128;
/// Most definition names in a `model` summary.
pub const MAX_DEFS: usize = 200;
/// Most references in a `model` summary.
pub const MAX_MODEL_REFS: usize = 200;
/// Most heading slugs in a Markdown summary.
pub const MAX_SECTIONS: usize = 200;
/// Most proofs a Markdown summary names.
pub const MAX_PROOFS: usize = 200;
/// Most ruling numbers a Markdown summary covers.
pub const MAX_COVERS: usize = 200;
/// Longest reference, a repo-relative path and a pointer, in bytes.
pub const MAX_REF: usize = 512;
/// Most step bindings in a `flow` summary.
pub const MAX_FLOW_NODES: usize = 200;

/// Why a file gave no summary. The code goes on the log in a `doc_read`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadCode {
    /// Over [`MAX_DOC_BYTES`], or more nodes than [`MAX_DOC_NODES`].
    TooLarge,
    /// Not UTF-8 text, or it has a NUL byte.
    NotText,
    /// The parser refused it.
    BadSyntax,
    /// Nested deeper than [`MAX_DOC_DEPTH`].
    TooDeep,
    /// An OpenAPI file that is not 3.x, or a schema that is not 2020-12.
    UnsupportedVersion,
    /// The file is gone, or ingest could not read it as a file of this size.
    NotFound,
}

impl ReadCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadCode::TooLarge => "too_large",
            ReadCode::NotText => "not_text",
            ReadCode::BadSyntax => "bad_syntax",
            ReadCode::TooDeep => "too_deep",
            ReadCode::UnsupportedVersion => "unsupported_version",
            ReadCode::NotFound => "not_found",
        }
    }
}

/// One operation of an `api` doc: its key (`GET /orders/{id}`) and the files
/// its request and response bodies refer to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiOp {
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub returns: Vec<String>,
}

/// A reference from a pointer in a `model` doc to another file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRef {
    pub from: String,
    pub to: String,
}

/// A step of a `flow` doc bound to a doc by a `%% kbl A -> path#section`
/// comment line ([`crate::flow::bindings`]): the node's id in the diagram, the
/// repo path of the doc, and the section it names, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowNode {
    pub id: String,
    pub doc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

impl FlowNode {
    /// Whether the binding is within its caps: an id with no space or control
    /// character, a plain repo path and a short plain section.
    pub fn plain(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= MAX_NAME
            && !self.id.chars().any(|c| c.is_control() || c.is_whitespace())
            && self.doc.len() <= MAX_DOC_FIELD
            && !self.doc.contains('#')
            && plain_ref(&self.doc)
            && self.section.as_ref().is_none_or(|s| {
                !s.is_empty() && s.len() <= MAX_SECTION && !s.chars().any(char::is_control)
            })
    }
}

/// What a file defines and refers to. Only the fields of the doc's kind are
/// set: `ops` for `api`, `defs` and `refs` for `model`, `sections` and
/// `covers` for the Markdown kinds, `nodes` for `flow`. A reference is a
/// repo-relative path and, after a `#`, a JSON pointer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocSummary {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<ApiOp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<ModelRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<u32>,
    /// What the `kbl` markers name as proof of each section's requirements.
    /// Format 43.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proofs: Vec<SpecProof>,
    /// The sections that state a requirement no proof covers. Format 43.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unproven: Vec<String>,
    /// When the doc asks for the EARS shapes, the sections with a requirement
    /// sentence in none of them. Format 52.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unshaped: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<FlowNode>,
}

/// How a section's requirements are proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofKind {
    /// A check CI runs, by its command or check name.
    Check,
    /// A holdout scenario set on the feature, by its name.
    Scenario,
    /// A property-based test, by its name: a check that holds over generated
    /// inputs, not a handful of cases. Format 52.
    Property,
}

/// One proof a spec's marker names, and the section it sits in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpecProof {
    pub section: String,
    pub kind: ProofKind,
    pub name: String,
}

impl DocSummary {
    /// Whether every list and string is within its cap, whatever the doc's
    /// kind. Cheap enough to run before a record is folded.
    pub fn within_caps(&self) -> bool {
        let name =
            |s: &String| !s.is_empty() && s.len() <= MAX_NAME && !s.chars().any(char::is_control);
        self.ops.len() <= MAX_OPS
            && self.ops.iter().all(|o| {
                name(&o.key)
                    && o.accepts.len() <= MAX_OP_REFS
                    && o.returns.len() <= MAX_OP_REFS
                    && o.accepts.iter().chain(&o.returns).all(|r| plain_ref(r))
            })
            && self.defs.len() <= MAX_DEFS
            && self.defs.iter().all(name)
            && self.refs.len() <= MAX_MODEL_REFS
            && self.refs.iter().all(|r| {
                plain_ref(&r.to) && r.from.len() <= MAX_REF && !r.from.chars().any(char::is_control)
            })
            && self.sections.len() <= MAX_SECTIONS
            && self.sections.iter().all(name)
            && self.sections.iter().collect::<BTreeSet<_>>().len() == self.sections.len()
            && self.covers.len() <= MAX_COVERS
            && self.proofs.len() <= MAX_PROOFS
            && self
                .proofs
                .iter()
                .all(|p| name(&p.section) && name(&p.name))
            && self.unproven.len() <= MAX_SECTIONS + 1
            && self.unproven.iter().all(name)
            && self.unshaped.len() <= MAX_SECTIONS + 1
            && self.unshaped.iter().all(name)
            && self.nodes.len() <= MAX_FLOW_NODES
            && self.nodes.iter().all(FlowNode::plain)
            && self
                .nodes
                .iter()
                .map(|n| &n.id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.nodes.len()
    }

    /// What of this summary a log at `format` holds: below 43 no proofs and no
    /// unproven sections, below 52 no unshaped sections, and a property proof
    /// as the check it also is. Ingest and the tracker cut a read to it, so
    /// the read lands at the log's format.
    pub fn fit_to(&mut self, format: u32) {
        if format < crate::work::FORMAT_V43 {
            self.proofs.clear();
            self.unproven.clear();
        }
        if format < crate::work::FORMAT_V52 {
            self.unshaped.clear();
            for p in &mut self.proofs {
                if p.kind == ProofKind::Property {
                    p.kind = ProofKind::Check;
                }
            }
        }
    }

    /// Whether this is a summary a doc of `kind` can have, within every cap.
    /// The fold checks it on a `doc_read`, so a record that did not come from
    /// [`summarize`] cannot flood it.
    pub fn fits(&self, kind: DocKind) -> bool {
        let ops = !self.ops.is_empty();
        let model = !self.defs.is_empty() || !self.refs.is_empty();
        let text = !self.sections.is_empty()
            || !self.covers.is_empty()
            || !self.proofs.is_empty()
            || !self.unproven.is_empty()
            || !self.unshaped.is_empty();
        let flow = !self.nodes.is_empty();
        self.within_caps()
            && match kind {
                DocKind::Api => !model && !text && !flow,
                DocKind::Model => !ops && !text && !flow,
                DocKind::Spec | DocKind::Design | DocKind::Component => !ops && !model && !flow,
                DocKind::Flow => !ops && !model && !text,
            }
    }
}

/// A reference as a summary holds it: a plain repo-relative path, then an
/// optional `#` and a pointer.
fn plain_ref(s: &str) -> bool {
    let (path, _) = s.split_once('#').unwrap_or((s, ""));
    !s.is_empty()
        && s.len() <= MAX_REF
        && !s.chars().any(char::is_control)
        && !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The summary of the file `bytes`, which is the doc at repo path `path`.
/// The path says whether to parse JSON (`.json`) or YAML, and what a relative
/// reference is relative to.
pub fn summarize(kind: DocKind, path: &str, bytes: &[u8]) -> Result<DocSummary, ReadCode> {
    if bytes.len() > MAX_DOC_BYTES {
        return Err(ReadCode::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ReadCode::NotText)?;
    if text.contains('\0') {
        return Err(ReadCode::NotText);
    }
    match kind {
        DocKind::Spec | DocKind::Design | DocKind::Component => Ok(markdown(text)),
        DocKind::Api => api(path, &parse(path, text)?),
        DocKind::Model => model(path, &parse(path, text)?),
        // The `%% kbl` lines alone, read by the same function the editor's
        // preview runs; the diagram itself is not parsed into the summary.
        DocKind::Flow => Ok(DocSummary {
            nodes: crate::flow::bindings(text).nodes,
            ..DocSummary::default()
        }),
    }
}

// ---- parsing ----------------------------------------------------------

fn parse(path: &str, text: &str) -> Result<Value, ReadCode> {
    let value = if path.to_ascii_lowercase().ends_with(".json") {
        if json_depth(text.as_bytes()) > MAX_DOC_DEPTH {
            return Err(ReadCode::TooDeep);
        }
        serde_json::from_str::<Value>(text).map_err(|_| ReadCode::BadSyntax)?
    } else {
        yaml(text)?
    };
    let mut nodes = 0;
    count(&value, &mut nodes)?;
    Ok(value)
}

/// The deepest nesting of brackets outside strings, found without recursing.
fn json_depth(bytes: &[u8]) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for &b in bytes {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

fn count(v: &Value, nodes: &mut usize) -> Result<(), ReadCode> {
    *nodes += 1;
    if *nodes > MAX_DOC_NODES {
        return Err(ReadCode::TooLarge);
    }
    match v {
        Value::Array(a) => a.iter().try_for_each(|x| count(x, nodes)),
        Value::Object(m) => m.values().try_for_each(|x| count(x, nodes)),
        _ => Ok(()),
    }
}

enum Frame {
    List(Vec<Value>),
    Map(Map<String, Value>, Option<String>),
}

/// The first YAML document as JSON values. Every scalar is a string, since
/// nothing here reads a number, and an alias is a null: the anchor's content
/// is never copied, so a document cannot grow past its own size.
fn yaml(text: &str) -> Result<Value, ReadCode> {
    let mut parser = Parser::new_from_str(text);
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Value> = None;
    let mut nodes = 0usize;
    loop {
        let (event, _) = parser.next_token().map_err(|_| ReadCode::BadSyntax)?;
        let done = match event {
            Event::StreamStart | Event::DocumentStart => None,
            Event::StreamEnd | Event::DocumentEnd => break,
            Event::Nothing => return Err(ReadCode::BadSyntax),
            Event::Scalar(s, ..) => {
                nodes += 1;
                Some(Value::String(s))
            }
            Event::Alias(_) => {
                nodes += 1;
                Some(Value::Null)
            }
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                nodes += 1;
                if stack.len() >= MAX_DOC_DEPTH {
                    return Err(ReadCode::TooDeep);
                }
                stack.push(if matches!(event, Event::SequenceStart(..)) {
                    Frame::List(Vec::new())
                } else {
                    Frame::Map(Map::new(), None)
                });
                None
            }
            Event::SequenceEnd | Event::MappingEnd => match stack.pop() {
                Some(Frame::List(v)) => Some(Value::Array(v)),
                Some(Frame::Map(m, None)) => Some(Value::Object(m)),
                _ => return Err(ReadCode::BadSyntax),
            },
        };
        if nodes > MAX_DOC_NODES {
            return Err(ReadCode::TooLarge);
        }
        let Some(value) = done else { continue };
        match stack.last_mut() {
            None => root = Some(value),
            Some(Frame::List(v)) => v.push(value),
            Some(Frame::Map(m, key)) => match key.take() {
                Some(k) => {
                    m.insert(k, value);
                }
                None => match value {
                    Value::String(k) => *key = Some(k),
                    // A key that is a list, a map or an alias names nothing a doc reads.
                    _ => return Err(ReadCode::BadSyntax),
                },
            },
        }
    }
    root.ok_or(ReadCode::BadSyntax)
}

// ---- references --------------------------------------------------------

enum Target {
    /// `#/pointer` in the same document.
    Inside(String),
    /// A repo-relative path, with `#pointer` when there is one.
    File(String),
    /// A URL, a path above the repo root or anything else not followed.
    Skip,
}

fn classify(own: &str, reference: &str) -> Target {
    let (path, fragment) = reference.split_once('#').unwrap_or((reference, ""));
    if fragment.chars().any(char::is_control) || path.chars().any(char::is_control) {
        return Target::Skip;
    }
    if path.is_empty() {
        return if fragment.is_empty() {
            Target::Skip
        } else {
            Target::Inside(fragment.to_owned())
        };
    }
    // A scheme (`https:`, `file:`), an absolute path or a query is not in the repo.
    let first = path.split('/').next().unwrap_or("");
    if path.starts_with('/') || path.contains('\\') || path.contains('?') || first.contains(':') {
        return Target::Skip;
    }
    let mut parts: Vec<&str> = own.split('/').collect();
    parts.pop();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Target::Skip;
                }
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return Target::Skip;
    }
    let mut out = parts.join("/");
    if out == own {
        return if fragment.is_empty() {
            Target::Skip
        } else {
            Target::Inside(fragment.to_owned())
        };
    }
    if !fragment.is_empty() {
        out.push('#');
        out.push_str(fragment);
    }
    if out.len() > MAX_REF
        || out
            .split('#')
            .next()
            .is_some_and(|p| p.len() > MAX_DOC_FIELD)
    {
        return Target::Skip;
    }
    Target::File(out)
}

/// The value a JSON pointer names in `root`.
fn lookup<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() {
        return Some(root);
    }
    let rest = pointer.strip_prefix('/')?;
    let mut at = root;
    for raw in rest.split('/') {
        let key = raw.replace("~1", "/").replace("~0", "~");
        at = match at {
            Value::Object(m) => m.get(&key)?,
            Value::Array(a) => a.get(key.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(at)
}

fn pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The files `start` refers to, following references inside the same
/// document up to [`MAX_REF_HOPS`] deep. Sorted, so a summary is the same on
/// every run.
fn files_under(
    root: &Value,
    start: &Value,
    own: &str,
    work: &mut usize,
) -> Result<Vec<String>, ReadCode> {
    let mut out = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![(start, 0usize)];
    while let Some((v, hops)) = stack.pop() {
        *work += 1;
        if *work > MAX_WORK {
            return Err(ReadCode::TooLarge);
        }
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    match (k.as_str(), x.as_str()) {
                        ("$ref", Some(r)) => match classify(own, r) {
                            Target::Inside(p) => {
                                if hops < MAX_REF_HOPS
                                    && seen.insert(p.clone())
                                    && let Some(t) = lookup(root, &p)
                                {
                                    stack.push((t, hops + 1));
                                }
                            }
                            Target::File(f) => {
                                out.insert(f);
                            }
                            Target::Skip => {}
                        },
                        _ => stack.push((x, hops)),
                    }
                }
            }
            Value::Array(a) => stack.extend(a.iter().map(|x| (x, hops))),
            _ => {}
        }
    }
    Ok(out.into_iter().take(MAX_OP_REFS).collect())
}

// ---- api ---------------------------------------------------------------

/// The operations a path item may hold, in the order a summary reads them.
pub const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

fn api(path: &str, root: &Value) -> Result<DocSummary, ReadCode> {
    let version = root.get("openapi").and_then(Value::as_str);
    if !version.is_some_and(|v| v.starts_with("3.")) {
        return Err(ReadCode::UnsupportedVersion);
    }
    let mut work = 0;
    let mut ops = Vec::new();
    if let Some(paths) = root.get("paths").and_then(Value::as_object) {
        for (route, item) in paths {
            for method in METHODS {
                let Some(op) = item.get(method) else { continue };
                let key = format!("{} {route}", method.to_ascii_uppercase());
                if key.len() > MAX_NAME || key.chars().any(char::is_control) {
                    continue;
                }
                let side = |name: &str, work: &mut usize| match op.get(name) {
                    Some(v) => files_under(root, v, path, work),
                    None => Ok(Vec::new()),
                };
                ops.push(ApiOp {
                    accepts: side("requestBody", &mut work)?,
                    returns: side("responses", &mut work)?,
                    key,
                });
            }
        }
    }
    ops.sort_by(|a, b| a.key.cmp(&b.key));
    ops.truncate(MAX_OPS);
    Ok(DocSummary {
        ops,
        ..DocSummary::default()
    })
}

// ---- model -------------------------------------------------------------

fn model(path: &str, root: &Value) -> Result<DocSummary, ReadCode> {
    if !matches!(root, Value::Object(_) | Value::Bool(_)) {
        return Err(ReadCode::BadSyntax);
    }
    if let Some(s) = root.get("$schema")
        && !s.as_str().is_some_and(|s| s.contains("2020-12"))
    {
        return Err(ReadCode::UnsupportedVersion);
    }
    let mut defs = BTreeSet::new();
    for table in ["$defs", "definitions"] {
        if let Some(m) = root.get(table).and_then(Value::as_object) {
            defs.extend(
                m.keys()
                    .filter(|k| {
                        !k.is_empty() && k.len() <= MAX_NAME && !k.chars().any(char::is_control)
                    })
                    .cloned(),
            );
        }
    }
    let mut refs = BTreeSet::new();
    let mut stack = vec![(root, String::new())];
    let mut work = 0usize;
    while let Some((v, at)) = stack.pop() {
        work += 1;
        if work > MAX_WORK {
            return Err(ReadCode::TooLarge);
        }
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if k == "$ref"
                        && let Some(r) = x.as_str()
                    {
                        if let Target::File(to) = classify(path, r)
                            && at.len() <= MAX_REF
                        {
                            refs.insert((at.clone(), to));
                        }
                    } else {
                        stack.push((x, format!("{at}/{}", pointer_key(k))));
                    }
                }
            }
            Value::Array(a) => {
                stack.extend(a.iter().enumerate().map(|(i, x)| (x, format!("{at}/{i}"))));
            }
            _ => {}
        }
    }
    Ok(DocSummary {
        defs: defs.into_iter().take(MAX_DEFS).collect(),
        refs: refs
            .into_iter()
            .take(MAX_MODEL_REFS)
            .map(|(from, to)| ModelRef { from, to })
            .collect(),
        ..DocSummary::default()
    })
}

// ---- markdown ----------------------------------------------------------

/// Heading slugs, the rulings the `<!-- kbl: D3 D5 -->` markers name, and the
/// proofs they name and the sections that state a requirement none covers, read
/// by the same outline the editor's margin draws
/// ([`crate::spec_marks::outline`]), so the two cannot disagree.
fn markdown(text: &str) -> DocSummary {
    let o = crate::spec_marks::outline(text);
    DocSummary {
        sections: o.sections.into_iter().map(|s| s.slug).collect(),
        covers: o.covers,
        proofs: o.proofs,
        unproven: o.unproven,
        unshaped: o.unshaped,
        ..DocSummary::default()
    }
}

#[cfg(test)]
mod tests;
