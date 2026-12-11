//! A JSON or YAML file as a tree that keeps where each part sits in the text,
//! so a form change can replace exactly the bytes it changes and nothing else.
//!
//! The limits are [`doc_read`](crate::doc_read)'s: the same byte, depth and
//! node caps, checked while parsing. A YAML alias is never expanded.

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

use crate::doc_read::{MAX_DOC_BYTES, MAX_DOC_DEPTH, MAX_DOC_NODES, ReadCode};

/// Which syntax the file is in. The path decides, as for a summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Syntax {
    Json,
    Yaml,
}

impl Syntax {
    pub(crate) fn of(path: &str) -> Syntax {
        if path.to_ascii_lowercase().ends_with(".json") {
            Syntax::Json
        } else {
            Syntax::Yaml
        }
    }
}

/// Why the form leaves a node to Text mode.
pub(crate) const LOCK_ALIAS: &str = "It is a YAML alias, which the form does not follow.";
pub(crate) const LOCK_ANCHOR: &str =
    "It has a YAML anchor or tag, which a form change could break.";
pub(crate) const LOCK_MERGE: &str = "It uses a YAML merge key, so its fields come from elsewhere.";
pub(crate) const LOCK_BLOCK: &str = "It is a block of text over several lines.";
pub(crate) const LOCK_LINES: &str = "Its value runs over several lines.";

#[derive(Debug, Clone)]
pub(crate) struct Node {
    /// Byte offsets of the node in the text. For a block YAML map or list, from
    /// its first key or dash to the end of its last line of content.
    pub start: usize,
    pub end: usize,
    /// Why a form may not change this node, when it may not.
    pub lock: Option<&'static str>,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// `flow` is JSON, or YAML in `{}` style.
    Map {
        entries: Vec<Entry>,
        flow: bool,
    },
    List {
        items: Vec<Item>,
        flow: bool,
    },
    /// The scalar's text as parsed. `quoted` is a JSON or YAML string in quotes.
    Scalar {
        text: String,
        quoted: bool,
    },
    Alias,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub key: String,
    pub key_start: usize,
    pub key_end: usize,
    pub value: Node,
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// Where the item starts: its `-` in a block list, else the value's start.
    pub at: usize,
    pub value: Node,
}

impl Node {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match &self.kind {
            Kind::Scalar { text, .. } => Some(text),
            _ => None,
        }
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        match &self.kind {
            Kind::Map { entries, .. } => entries,
            _ => &[],
        }
    }

    pub(crate) fn items(&self) -> &[Item] {
        match &self.kind {
            Kind::List { items, .. } => items,
            _ => &[],
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Node> {
        self.entries()
            .iter()
            .find(|e| e.key == key)
            .map(|e| &e.value)
    }

    pub(crate) fn is_map(&self) -> bool {
        matches!(self.kind, Kind::Map { .. })
    }

    /// A container written in block style, so edits go by lines.
    pub(crate) fn is_block(&self) -> bool {
        matches!(
            self.kind,
            Kind::Map { flow: false, .. } | Kind::List { flow: false, .. }
        )
    }
}

/// One part of a JSON pointer, escaped.
pub(crate) fn pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// A pointer's parts, unescaped. None when it does not start with `/` and is not empty.
pub(crate) fn pointer_parts(pointer: &str) -> Option<Vec<String>> {
    if pointer.is_empty() {
        return Some(Vec::new());
    }
    Some(
        pointer
            .strip_prefix('/')?
            .split('/')
            .map(|p| p.replace("~1", "/").replace("~0", "~"))
            .collect(),
    )
}

/// The node a pointer names, with the nodes on the way to it (root first).
pub(crate) fn walk<'a>(root: &'a Node, pointer: &str) -> Option<Vec<&'a Node>> {
    let mut path = vec![root];
    for part in pointer_parts(pointer)? {
        let at = *path.last()?;
        let next = match &at.kind {
            Kind::Map { entries, .. } => entries.iter().find(|e| e.key == part).map(|e| &e.value),
            Kind::List { items, .. } => part
                .parse::<usize>()
                .ok()
                .and_then(|i| items.get(i))
                .map(|i| &i.value),
            _ => None,
        }?;
        path.push(next);
    }
    Some(path)
}

pub(crate) fn parse(syntax: Syntax, text: &str) -> Result<Node, ReadCode> {
    if text.len() > MAX_DOC_BYTES {
        return Err(ReadCode::TooLarge);
    }
    if text.contains('\0') {
        return Err(ReadCode::NotText);
    }
    match syntax {
        Syntax::Json => {
            let mut j = Json {
                s: text.as_bytes(),
                text,
                i: 0,
                nodes: 0,
            };
            j.space();
            let v = j.value(0)?;
            j.space();
            if j.i != j.s.len() {
                return Err(ReadCode::BadSyntax);
            }
            Ok(v)
        }
        Syntax::Yaml => yaml(text),
    }
}

// ---- JSON ----------------------------------------------------------------

struct Json<'a> {
    s: &'a [u8],
    text: &'a str,
    i: usize,
    nodes: usize,
}

impl Json<'_> {
    fn space(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.s.get(self.i) == Some(&b) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn count(&mut self) -> Result<(), ReadCode> {
        self.nodes += 1;
        if self.nodes > MAX_DOC_NODES {
            Err(ReadCode::TooLarge)
        } else {
            Ok(())
        }
    }

    fn string(&mut self) -> Result<(String, usize, usize), ReadCode> {
        let start = self.i;
        if !self.eat(b'"') {
            return Err(ReadCode::BadSyntax);
        }
        loop {
            match self.s.get(self.i) {
                None | Some(b'\n') => return Err(ReadCode::BadSyntax),
                Some(b'\\') => self.i += 2,
                Some(b'"') => {
                    self.i += 1;
                    break;
                }
                Some(_) => self.i += 1,
            }
        }
        let raw = self.text.get(start..self.i).ok_or(ReadCode::BadSyntax)?;
        let decoded = serde_json::from_str::<String>(raw).map_err(|_| ReadCode::BadSyntax)?;
        Ok((decoded, start, self.i))
    }

    fn value(&mut self, depth: usize) -> Result<Node, ReadCode> {
        self.count()?;
        let start = self.i;
        match self.s.get(self.i) {
            Some(b'{') | Some(b'[') => {
                if depth >= MAX_DOC_DEPTH {
                    return Err(ReadCode::TooDeep);
                }
                let map = self.s[self.i] == b'{';
                self.i += 1;
                self.space();
                let mut entries = Vec::new();
                let mut items = Vec::new();
                let close = if map { b'}' } else { b']' };
                if !self.eat(close) {
                    loop {
                        if map {
                            let (key, key_start, key_end) = self.string()?;
                            self.space();
                            if !self.eat(b':') {
                                return Err(ReadCode::BadSyntax);
                            }
                            self.space();
                            let value = self.value(depth + 1)?;
                            entries.push(Entry {
                                key,
                                key_start,
                                key_end,
                                value,
                            });
                        } else {
                            let value = self.value(depth + 1)?;
                            items.push(Item {
                                at: value.start,
                                value,
                            });
                        }
                        self.space();
                        if self.eat(close) {
                            break;
                        }
                        if !self.eat(b',') {
                            return Err(ReadCode::BadSyntax);
                        }
                        self.space();
                    }
                }
                let kind = if map {
                    Kind::Map {
                        entries,
                        flow: true,
                    }
                } else {
                    Kind::List { items, flow: true }
                };
                Ok(Node {
                    start,
                    end: self.i,
                    lock: None,
                    kind,
                })
            }
            Some(b'"') => {
                let (text, start, end) = self.string()?;
                Ok(Node {
                    start,
                    end,
                    lock: None,
                    kind: Kind::Scalar { text, quoted: true },
                })
            }
            Some(_) => {
                while self.i < self.s.len()
                    && matches!(self.s[self.i], b'-' | b'+' | b'.' | b'0'..=b'9' | b'a'..=b'z' | b'E')
                {
                    self.i += 1;
                }
                let raw = &self.text[start..self.i];
                let ok = matches!(raw, "true" | "false" | "null")
                    || serde_json::from_str::<serde_json::Number>(raw).is_ok();
                if !ok {
                    return Err(ReadCode::BadSyntax);
                }
                Ok(Node {
                    start,
                    end: self.i,
                    lock: None,
                    kind: Kind::Scalar {
                        text: raw.to_owned(),
                        quoted: false,
                    },
                })
            }
            None => Err(ReadCode::BadSyntax),
        }
    }
}

// ---- YAML ----------------------------------------------------------------

enum Frame {
    List {
        start: usize,
        flow: bool,
        lock: Option<&'static str>,
        items: Vec<Item>,
    },
    Map {
        start: usize,
        flow: bool,
        lock: Option<&'static str>,
        entries: Vec<Entry>,
        key: Option<Node>,
    },
}

/// The byte offset where the line holding `at` starts.
pub(crate) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The byte offset of the end of the line holding `at`, before its newline.
pub(crate) fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The column of `at`, in bytes from its line's start.
pub(crate) fn column(text: &str, at: usize) -> usize {
    at - line_start(text, at)
}

/// The leading spaces of the line holding `at`.
pub(crate) fn line_indent(text: &str, at: usize) -> usize {
    let s = line_start(text, at);
    text[s..].bytes().take_while(|b| *b == b' ').count()
}

/// The end of a block node that starts on the line of `at` and owns every
/// following line indented past `col` (blank lines and comments between them
/// included). Trailing blank lines and comments are left to what follows.
pub(crate) fn block_end(text: &str, at: usize, col: usize) -> usize {
    lines_end(text, at, |indent, _| indent > col)
}

/// The end of a block map or list whose first key or dash is at column `col`:
/// later lines at that column are its own siblings (a `- ` line, for a list).
fn container_end(text: &str, at: usize, col: usize, list: bool) -> usize {
    lines_end(text, at, |indent, rest| {
        indent > col || (indent == col && (!list || rest == "-" || rest.starts_with("- ")))
    })
}

fn lines_end(text: &str, at: usize, owns: impl Fn(usize, &str) -> bool) -> usize {
    let mut end = line_end(text, at);
    let mut next = end;
    while next < text.len() {
        let s = next + 1;
        let e = line_end(text, s);
        let line = &text[s..e];
        let indent = line.bytes().take_while(|b| *b == b' ').count();
        let rest = line[indent..].trim_end();
        if rest.is_empty() || rest.starts_with('#') {
            next = e;
            continue;
        }
        if !owns(indent, rest) {
            break;
        }
        end = e;
        next = e;
    }
    end
}

/// Where a scalar that starts at `start` ends, by its style. None for a
/// scalar that the form leaves to Text mode, with its reason.
fn scalar_end(
    text: &str,
    start: usize,
    value: &str,
    style: TScalarStyle,
) -> Result<usize, &'static str> {
    let b = text.as_bytes();
    match style {
        TScalarStyle::Plain => {
            if text[start..].starts_with(value) && !value.contains('\n') {
                Ok(start + value.len())
            } else {
                Err(LOCK_LINES)
            }
        }
        TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted => {
            let q = if style == TScalarStyle::SingleQuoted {
                b'\''
            } else {
                b'"'
            };
            if b.get(start) != Some(&q) {
                return Err(LOCK_ANCHOR);
            }
            let mut i = start + 1;
            while i < b.len() {
                match b[i] {
                    b'\n' => return Err(LOCK_LINES),
                    b'\\' if q == b'"' => i += 2,
                    c if c == q => {
                        if q == b'\'' && b.get(i + 1) == Some(&b'\'') {
                            i += 2;
                        } else {
                            return Ok(i + 1);
                        }
                    }
                    _ => i += 1,
                }
            }
            Err(LOCK_LINES)
        }
        TScalarStyle::Literal | TScalarStyle::Folded => Err(LOCK_BLOCK),
    }
}

/// Where each line starts, in bytes.
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// The byte offset of a scanner position. The scanner's own index counts
/// characters, and counts bytes inside block scalars, so it is not usable as
/// an offset; its line (from 1) and column (characters from 0) are.
fn byte_at(text: &str, starts: &[usize], line: usize, col: usize) -> usize {
    let Some(&start) = starts.get(line.saturating_sub(1)) else {
        return text.len();
    };
    let end = starts.get(line).copied().unwrap_or(text.len());
    text[start..end]
        .char_indices()
        .nth(col)
        .map_or(end, |(i, _)| start + i)
}

fn yaml(text: &str) -> Result<Node, ReadCode> {
    let mut parser = Parser::new_from_str(text);
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Node> = None;
    let mut nodes = 0usize;
    let starts = line_starts(text);
    loop {
        let (event, mark) = parser.next_token().map_err(|_| ReadCode::BadSyntax)?;
        let at = byte_at(text, &starts, mark.line(), mark.col());
        let is_map = matches!(event, Event::MappingStart(..));
        let done = match event {
            Event::StreamStart | Event::DocumentStart => None,
            Event::StreamEnd | Event::DocumentEnd => break,
            Event::Nothing => return Err(ReadCode::BadSyntax),
            Event::Scalar(s, style, anchor, tag) => {
                nodes += 1;
                let (end, lock) = match scalar_end(text, at, &s, style) {
                    Ok(end) => (end, (anchor != 0 || tag.is_some()).then_some(LOCK_ANCHOR)),
                    Err(why) => (at, Some(why)),
                };
                let quoted = matches!(
                    style,
                    TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted
                );
                Some(Node {
                    start: at,
                    end,
                    lock,
                    kind: Kind::Scalar { text: s, quoted },
                })
            }
            Event::Alias(_) => {
                nodes += 1;
                Some(Node {
                    start: at,
                    end: at,
                    lock: Some(LOCK_ALIAS),
                    kind: Kind::Alias,
                })
            }
            Event::SequenceStart(anchor, tag) | Event::MappingStart(anchor, tag) => {
                nodes += 1;
                if stack.len() >= MAX_DOC_DEPTH {
                    return Err(ReadCode::TooDeep);
                }
                let map = is_map;
                let flow = text.as_bytes().get(at) == Some(if map { &b'{' } else { &b'[' });
                let lock = (anchor != 0 || tag.is_some()).then_some(LOCK_ANCHOR);
                stack.push(if map {
                    Frame::Map {
                        start: at,
                        flow,
                        lock,
                        entries: Vec::new(),
                        key: None,
                    }
                } else {
                    Frame::List {
                        start: at,
                        flow,
                        lock,
                        items: Vec::new(),
                    }
                });
                None
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let node = match stack.pop() {
                    Some(Frame::List {
                        start,
                        flow,
                        lock,
                        items,
                    }) => {
                        let (start, end) = if flow {
                            (start, closing(text, at, b']')?)
                        } else {
                            let first = items.first().map_or(start, |i| i.at);
                            (first, container_end(text, first, column(text, first), true))
                        };
                        Node {
                            start,
                            end,
                            lock,
                            kind: Kind::List { items, flow },
                        }
                    }
                    Some(Frame::Map {
                        start,
                        flow,
                        mut lock,
                        entries,
                        key: None,
                    }) => {
                        if entries.iter().any(|e| e.key == "<<") {
                            lock = lock.or(Some(LOCK_MERGE));
                        }
                        let (start, end) = if flow {
                            (start, closing(text, at, b'}')?)
                        } else {
                            let first = entries.first().map_or(start, |e| e.key_start);
                            (
                                first,
                                container_end(text, first, column(text, first), false),
                            )
                        };
                        Node {
                            start,
                            end,
                            lock,
                            kind: Kind::Map { entries, flow },
                        }
                    }
                    _ => return Err(ReadCode::BadSyntax),
                };
                Some(node)
            }
        };
        if nodes > MAX_DOC_NODES {
            return Err(ReadCode::TooLarge);
        }
        let Some(mut value) = done else { continue };
        match stack.last_mut() {
            None => root = Some(value),
            Some(Frame::List { flow, items, .. }) => {
                let at = if *flow {
                    value.start
                } else {
                    dash_before(text, value.start)
                };
                // A block scalar or a long plain value has no end from the parser: its lines are its own.
                if !*flow && matches!(value.kind, Kind::Scalar { .. }) && value.end == value.start {
                    value.end = block_end(text, at, column(text, at));
                }
                items.push(Item { at, value });
            }
            Some(Frame::Map {
                flow, entries, key, ..
            }) => match key.take() {
                Some(k) => {
                    let Kind::Scalar { text: name, .. } = k.kind else {
                        return Err(ReadCode::BadSyntax);
                    };
                    if !*flow
                        && matches!(value.kind, Kind::Scalar { .. } | Kind::Alias)
                        && value.end == value.start
                    {
                        value.end = block_end(text, k.start, column(text, k.start));
                    }
                    entries.push(Entry {
                        key: name,
                        key_start: k.start,
                        key_end: if k.end > k.start { k.end } else { k.start },
                        value,
                    });
                }
                None => match value.kind {
                    Kind::Scalar { .. } if value.lock.is_none() => *key = Some(value),
                    // A key that is a list, a map, an alias or spans lines names nothing a form edits.
                    _ => return Err(ReadCode::BadSyntax),
                },
            },
        }
    }
    root.ok_or(ReadCode::BadSyntax)
}

/// The `-` that starts a block list item whose value starts at `at`.
fn dash_before(text: &str, at: usize) -> usize {
    let b = text.as_bytes();
    let mut i = at;
    while i > 0 {
        i -= 1;
        match b[i] {
            b' ' | b'\n' | b'\r' | b'\t' => {}
            b'-' => return i,
            _ => break,
        }
    }
    at
}

/// The offset just past the flow bracket the parser ended a collection at.
fn closing(text: &str, at: usize, bracket: u8) -> Result<usize, ReadCode> {
    let b = text.as_bytes();
    if b.get(at) == Some(&bracket) {
        return Ok(at + 1);
    }
    // Some versions mark the token after the bracket; look back over spaces for it.
    let mut i = at;
    while i > 0 {
        i -= 1;
        match b[i] {
            b' ' | b'\n' | b'\r' | b'\t' => {}
            c if c == bracket => return Ok(i + 1),
            _ => break,
        }
    }
    Err(ReadCode::BadSyntax)
}
