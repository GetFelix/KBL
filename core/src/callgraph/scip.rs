//! A bounded reader for the part of a SCIP index (`index.scip`, protobuf) a
//! call graph needs, and the rule that turns it into a [`CallGraph`].
//!
//! The workspace has no protobuf library of its own (one is only in the lock
//! file under the tracing exporter), and adding a dependency is the repo
//! owner's decision, so this reads the wire format by hand. It reads only
//! these fields of `scip.proto` and skips every other one without looking
//! inside it:
//!
//! - `Index.documents` (2)
//! - `Document.relative_path` (1), `Document.occurrences` (2)
//! - `Occurrence.range` (1), `Occurrence.symbol` (2), `Occurrence.symbol_roles`
//!   (3), `Occurrence.enclosing_range` (7)
//!
//! Every length is checked against what is left before anything is taken, a
//! varint is at most ten bytes, groups (wire types 3 and 4) are refused, and
//! the input, the documents, the occurrences and each string are bounded
//! ([`MAX_SCIP_BYTES`], [`MAX_DOCUMENTS`], [`MAX_OCCURRENCES`],
//! [`MAX_STRING`]). Nesting is fixed by the schema walk: the reader never
//! descends further than an occurrence, so a deep file costs nothing.

use std::collections::{BTreeMap, BTreeSet};

use super::{CallGraph, IndexCode, MAX_EDGES, MAX_NODES, Node, check_symbol};

/// Largest SCIP file read, in bytes.
pub const MAX_SCIP_BYTES: usize = 512 * 1024 * 1024;
/// Most documents read.
pub const MAX_DOCUMENTS: usize = 200_000;
/// Most occurrences read, across all documents.
pub const MAX_OCCURRENCES: usize = 50_000_000;
/// Longest string field read (a path or a symbol). A longer symbol is
/// skipped by the graph anyway; this bounds what one field can cost.
pub const MAX_STRING: usize = 64 * 1024;
/// `SymbolRole.Definition`.
const DEFINITION: i64 = 1;

/// Why a SCIP file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScipError {
    TooLarge,
    /// A wire-format fault: a truncated field, a bad varint, a group, a
    /// string that is not UTF-8, or a field of the wrong wire type.
    Malformed(&'static str),
    TooManyDocuments,
    TooManyOccurrences,
    /// The graph built is over [`MAX_NODES`] or [`MAX_EDGES`].
    TooBig(IndexCode),
}

impl std::fmt::Display for ScipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScipError::TooLarge => write!(f, "the SCIP file is over {MAX_SCIP_BYTES} bytes"),
            ScipError::Malformed(why) => write!(f, "the SCIP file is malformed: {why}"),
            ScipError::TooManyDocuments => write!(f, "more than {MAX_DOCUMENTS} documents"),
            ScipError::TooManyOccurrences => write!(f, "more than {MAX_OCCURRENCES} occurrences"),
            ScipError::TooBig(code) => write!(f, "the call graph is too big: {}", code.as_str()),
        }
    }
}

impl std::error::Error for ScipError {}

/// One occurrence as the graph rule reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// `[start line, start char, end line, end char]`, lines from 0.
    pub range: [i32; 4],
    pub symbol: String,
    pub roles: i64,
    pub enclosing: Option<[i32; 4]>,
}

/// One document: its path and occurrences.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    pub path: String,
    pub occurrences: Vec<Occurrence>,
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, at: 0 }
    }

    fn done(&self) -> bool {
        self.at >= self.buf.len()
    }

    fn varint(&mut self) -> Result<u64, ScipError> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = *self
                .buf
                .get(self.at)
                .ok_or(ScipError::Malformed("truncated varint"))?;
            self.at += 1;
            if i == 9 && b > 1 {
                return Err(ScipError::Malformed("varint over 64 bits"));
            }
            out |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(ScipError::Malformed("varint over ten bytes"))
    }

    fn bytes(&mut self) -> Result<&'a [u8], ScipError> {
        let len = usize::try_from(self.varint()?).map_err(|_| ScipError::Malformed("length"))?;
        let end = self
            .at
            .checked_add(len)
            .filter(|e| *e <= self.buf.len())
            .ok_or(ScipError::Malformed("length past the end"))?;
        let out = &self.buf[self.at..end];
        self.at = end;
        Ok(out)
    }

    /// The next field's number and wire type.
    fn tag(&mut self) -> Result<(u64, u8), ScipError> {
        let tag = self.varint()?;
        let wire = (tag & 7) as u8;
        let field = tag >> 3;
        if field == 0 {
            return Err(ScipError::Malformed("field number 0"));
        }
        Ok((field, wire))
    }

    /// Skips a field's value of wire type `wire`.
    fn skip(&mut self, wire: u8) -> Result<(), ScipError> {
        let n = match wire {
            0 => {
                self.varint()?;
                return Ok(());
            }
            1 => 8,
            2 => {
                self.bytes()?;
                return Ok(());
            }
            5 => 4,
            _ => return Err(ScipError::Malformed("group or unknown wire type")),
        };
        if self.at + n > self.buf.len() {
            return Err(ScipError::Malformed("fixed field past the end"));
        }
        self.at += n;
        Ok(())
    }
}

fn string(bytes: &[u8]) -> Result<String, ScipError> {
    if bytes.len() > MAX_STRING {
        return Err(ScipError::Malformed("string over the limit"));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| ScipError::Malformed("string not UTF-8"))
}

/// A SCIP range: three or four int32s, packed or not. Anything else is none.
fn range(values: &[i32]) -> Option<[i32; 4]> {
    match *values {
        [l, c, e] => Some([l, c, l, e]),
        [l, c, el, ec] => Some([l, c, el, ec]),
        _ => None,
    }
}

/// Appends a repeated int32, packed (wire type 2) or one value (wire type 0).
fn ints(r: &mut Reader<'_>, wire: u8, into: &mut Vec<i32>) -> Result<(), ScipError> {
    match wire {
        0 => into.push(r.varint()? as i32),
        2 => {
            let mut inner = Reader::new(r.bytes()?);
            while !inner.done() {
                if into.len() >= 8 {
                    return Err(ScipError::Malformed("range over eight values"));
                }
                into.push(inner.varint()? as i32);
            }
        }
        _ => return Err(ScipError::Malformed("range wire type")),
    }
    if into.len() > 8 {
        return Err(ScipError::Malformed("range over eight values"));
    }
    Ok(())
}

fn occurrence(buf: &[u8]) -> Result<Option<Occurrence>, ScipError> {
    let mut r = Reader::new(buf);
    let (mut rng, mut enc) = (Vec::new(), Vec::new());
    let (mut symbol, mut roles) = (String::new(), 0i64);
    while !r.done() {
        match r.tag()? {
            (1, w @ (0 | 2)) => ints(&mut r, w, &mut rng)?,
            (2, 2) => symbol = string(r.bytes()?)?,
            (3, 0) => roles = r.varint()? as i64,
            (7, w @ (0 | 2)) => ints(&mut r, w, &mut enc)?,
            (1 | 2 | 3 | 7, _) => return Err(ScipError::Malformed("occurrence wire type")),
            (_, w) => r.skip(w)?,
        }
    }
    let Some(range) = range(&rng) else {
        return Ok(None);
    };
    Ok(Some(Occurrence {
        range,
        symbol,
        roles,
        enclosing: range_or_none(&enc),
    }))
}

fn range_or_none(values: &[i32]) -> Option<[i32; 4]> {
    if values.is_empty() {
        None
    } else {
        range(values)
    }
}

/// Reads the documents of a SCIP index, bounded as the module says.
pub fn read(bytes: &[u8]) -> Result<Vec<Document>, ScipError> {
    if bytes.len() > MAX_SCIP_BYTES {
        return Err(ScipError::TooLarge);
    }
    let mut r = Reader::new(bytes);
    let mut docs = Vec::new();
    let mut occurrences = 0usize;
    while !r.done() {
        match r.tag()? {
            (2, 2) => {
                if docs.len() >= MAX_DOCUMENTS {
                    return Err(ScipError::TooManyDocuments);
                }
                let mut d = Reader::new(r.bytes()?);
                let mut doc = Document::default();
                while !d.done() {
                    match d.tag()? {
                        (1, 2) => doc.path = string(d.bytes()?)?,
                        (2, 2) => {
                            occurrences += 1;
                            if occurrences > MAX_OCCURRENCES {
                                return Err(ScipError::TooManyOccurrences);
                            }
                            if let Some(o) = occurrence(d.bytes()?)? {
                                doc.occurrences.push(o);
                            }
                        }
                        (1 | 2, _) => return Err(ScipError::Malformed("document wire type")),
                        (_, w) => d.skip(w)?,
                    }
                }
                docs.push(doc);
            }
            (2, _) => return Err(ScipError::Malformed("index wire type")),
            (_, w) => r.skip(w)?,
        }
    }
    Ok(docs)
}

/// Whether a SCIP symbol names something that can be called: a global symbol
/// whose last descriptor is a method, `name(disambiguator).`.
pub fn callable(symbol: &str) -> bool {
    !symbol.starts_with("local ") && symbol.ends_with(").")
}

/// A line and column in a document, from zero.
type Pos = (i32, i32);

fn before(a: Pos, b: Pos) -> bool {
    a <= b
}

/// What a conversion kept and what it skipped, for the tool to report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Callable symbols over [`crate::work::MAX_SYMBOL`] bytes, or with a
    /// control character, or in a document whose path is not plain.
    pub symbols: usize,
    /// A second definition of one symbol: the first in path and line order counts.
    pub repeated: usize,
}

/// The call graph of a SCIP index at `commit`, by one rule:
///
/// - a node is each global callable symbol ([`callable`]) at its first
///   definition, in path and line order;
/// - a definition spans its `enclosing_range` when the indexer gives one, and
///   otherwise runs from its line to the line before the next definition in
///   the same document;
/// - an edge goes from the innermost callable definition whose span holds a
///   reference (an occurrence that is not a definition) to the callable
///   symbol referred to, when that symbol is a node and not the caller itself.
///
/// The rule reads the index and nothing else, so the same index always gives
/// the same graph.
pub fn to_callgraph(docs: &[Document], commit: &str) -> Result<(CallGraph, Skipped), ScipError> {
    let mut skipped = Skipped::default();
    let mut sorted: Vec<&Document> = docs.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    // First definition of each callable symbol.
    let mut nodes: Vec<Node> = Vec::new();
    let mut at: BTreeMap<&str, u32> = BTreeMap::new();
    for doc in &sorted {
        let mut defs: Vec<&Occurrence> = doc
            .occurrences
            .iter()
            .filter(|o| o.roles & DEFINITION != 0 && callable(&o.symbol))
            .collect();
        defs.sort_by_key(|o| (o.range[0], o.range[1]));
        for o in defs {
            if check_symbol(&o.symbol).is_err() || !super::plain_file(&doc.path) || o.range[0] < 0 {
                skipped.symbols += 1;
                continue;
            }
            if at.contains_key(o.symbol.as_str()) {
                skipped.repeated += 1;
                continue;
            }
            if nodes.len() >= MAX_NODES {
                return Err(ScipError::TooBig(IndexCode::TooManyNodes));
            }
            at.insert(&o.symbol, nodes.len() as u32);
            nodes.push(Node {
                symbol: o.symbol.clone(),
                file: doc.path.clone(),
                line: (o.range[0] as u32).saturating_add(1),
            });
        }
    }
    let mut edges: BTreeSet<(u32, u32)> = BTreeSet::new();
    for doc in &sorted {
        // Every definition in the document, in position order, for the spans.
        let mut defs: Vec<&Occurrence> = doc
            .occurrences
            .iter()
            .filter(|o| o.roles & DEFINITION != 0)
            .collect();
        defs.sort_by_key(|o| (o.range[0], o.range[1]));
        let spans: Vec<(u32, Pos, Pos)> = defs
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                let caller = *at.get(o.symbol.as_str())?;
                // Only the definition that made the node spans for it.
                if nodes[caller as usize].file != doc.path
                    || nodes[caller as usize].line != (o.range[0] as u32).saturating_add(1)
                {
                    return None;
                }
                let (start, end) = match o.enclosing {
                    Some(e) => ((e[0], e[1]), (e[2], e[3])),
                    None => {
                        let next = defs[i + 1..]
                            .iter()
                            .map(|d| d.range[0])
                            .find(|l| *l > o.range[0])
                            .map_or(i32::MAX, |l| l - 1);
                        ((o.range[0], o.range[1]), (next, i32::MAX))
                    }
                };
                Some((caller, start, end))
            })
            .collect();
        for o in &doc.occurrences {
            if o.roles & DEFINITION != 0 {
                continue;
            }
            let Some(&callee) = at.get(o.symbol.as_str()) else {
                continue;
            };
            let pos = (o.range[0], o.range[1]);
            // The innermost span holding the reference: the latest start.
            let caller = spans
                .iter()
                .filter(|(_, s, e)| before(*s, pos) && before(pos, *e))
                .max_by_key(|(_, s, _)| *s)
                .map(|(c, _, _)| *c);
            if let Some(caller) = caller
                && caller != callee
            {
                edges.insert((caller, callee));
                if edges.len() > MAX_EDGES {
                    return Err(ScipError::TooBig(IndexCode::TooManyEdges));
                }
            }
        }
    }
    let graph = CallGraph::new(commit.to_owned(), nodes, edges.into_iter().collect())
        .map_err(ScipError::TooBig)?;
    Ok((graph, skipped))
}

#[cfg(test)]
mod tests;
