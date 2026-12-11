//! Text edits that change one part of a JSON or YAML file and leave the rest as
//! written: comments, key order, quoting and indentation elsewhere.

use serde_json::Value;

use super::spans::{
    Kind, Node, Syntax, column, line_end, line_indent, line_start, pointer_parts, walk,
};

/// Replace `start..end` (bytes) with `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Why an edit was not made. The message is shown as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused(pub String);

pub(crate) fn refuse<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(why.into()))
}

/// The indentation step the file uses: the smallest indent of a nested line
/// over its parent, or 2.
pub(crate) fn step(text: &str) -> usize {
    let mut best = usize::MAX;
    let mut prev: Option<usize> = None;
    for line in text.lines() {
        let indent = line.bytes().take_while(|b| *b == b' ').count();
        let rest = line[indent..].trim();
        if rest.is_empty() || rest.starts_with('#') {
            continue;
        }
        if let Some(p) = prev
            && indent > p
        {
            best = best.min(indent - p);
        }
        prev = Some(indent);
    }
    if (1..=8).contains(&best) { best } else { 2 }
}

// ---- rendering -----------------------------------------------------------

/// A YAML string that needs no quotes and reads back as the same string.
fn yaml_plain(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    !s.is_empty()
        && s.len() <= 200
        && s.trim() == s
        && !matches!(
            lower.as_str(),
            "true"
                | "false"
                | "null"
                | "yes"
                | "no"
                | "on"
                | "off"
                | "y"
                | "n"
                | "~"
                | ".inf"
                | ".nan"
        )
        && s.parse::<f64>().is_err()
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.' | '/'))
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '$' | '.' | '/' | '-' | ' ' | '(' | ')' | '\'')
        })
        && !s.contains(" #")
        && !s.starts_with("0x")
}

pub(crate) fn scalar(syntax: Syntax, v: &Value) -> String {
    match v {
        Value::String(s) if syntax == Syntax::Yaml && yaml_plain(s) => s.clone(),
        _ => serde_json::to_string(v).unwrap_or_default(),
    }
}

pub(crate) fn key(syntax: Syntax, k: &str) -> String {
    match syntax {
        Syntax::Json => serde_json::to_string(k).unwrap_or_default(),
        Syntax::Yaml => scalar(syntax, &Value::String(k.to_owned())),
    }
}

fn is_container(v: &Value) -> bool {
    matches!(v, Value::Array(a) if !a.is_empty()) || matches!(v, Value::Object(m) if !m.is_empty())
}

/// A value in flow style: JSON, which is also YAML. `pretty` lays it over lines at `indent`.
pub(crate) fn flow(syntax: Syntax, v: &Value, indent: usize, step: usize, pretty: bool) -> String {
    let pad = |n: usize| " ".repeat(n);
    match v {
        Value::Object(m) if !m.is_empty() => {
            let parts: Vec<String> = m
                .iter()
                .map(|(k, x)| {
                    format!(
                        "{}: {}",
                        key(syntax, k),
                        flow(syntax, x, indent + step, step, pretty)
                    )
                })
                .collect();
            if pretty {
                format!(
                    "{{\n{}{}\n{}}}",
                    pad(indent + step),
                    parts.join(&format!(",\n{}", pad(indent + step))),
                    pad(indent)
                )
            } else {
                format!("{{ {} }}", parts.join(", "))
            }
        }
        Value::Array(a) if !a.is_empty() => {
            let parts: Vec<String> = a
                .iter()
                .map(|x| flow(syntax, x, indent + step, step, false))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(_) => "{}".into(),
        Value::Array(_) => "[]".into(),
        _ => scalar(syntax, v),
    }
}

/// The YAML lines of a map or list at `indent`, with no newline before the first.
fn yaml_block(v: &Value, indent: usize, step: usize) -> String {
    let pad = " ".repeat(indent);
    match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| {
                format!(
                    "{pad}{}{}",
                    key(Syntax::Yaml, k),
                    after_key(x, indent, step)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Array(a) => a
            .iter()
            .map(|x| format!("{pad}- {}", item_text(x, indent, step)))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => format!("{pad}{}", scalar(Syntax::Yaml, v)),
    }
}

/// What follows a YAML key: `: value`, or `:` and the value's lines below it.
pub(crate) fn after_key(v: &Value, indent: usize, step: usize) -> String {
    if is_container(v) {
        format!(":\n{}", yaml_block(v, indent + step, step))
    } else {
        format!(": {}", scalar_or_flow(v))
    }
}

fn scalar_or_flow(v: &Value) -> String {
    match v {
        Value::Object(_) | Value::Array(_) => flow(Syntax::Yaml, v, 0, 2, false),
        _ => scalar(Syntax::Yaml, v),
    }
}

/// A block list item's text after its `- `, with later lines at the item's content column.
fn item_text(v: &Value, dash_col: usize, step: usize) -> String {
    match v {
        Value::Object(m) if !m.is_empty() => {
            let inner = yaml_block(v, dash_col + 2, step);
            // The first key goes on the dash's line.
            inner[dash_col + 2..].to_owned()
        }
        _ => scalar_or_flow(v),
    }
}

// ---- edits on the tree ---------------------------------------------------

pub(crate) struct Doc<'a> {
    pub text: &'a str,
    pub syntax: Syntax,
    pub root: &'a Node,
    pub step: usize,
}

impl Doc<'_> {
    fn locked(&self, path: &[&Node]) -> Result<(), Refused> {
        if let Some(why) = path.iter().find_map(|n| n.lock) {
            return refuse(format!("This part is edited in Text mode only. {why}"));
        }
        Ok(())
    }

    /// Whether a flow container spreads over lines, so an addition goes on a line of its own.
    fn spread(&self, n: &Node) -> bool {
        self.text[n.start..n.end].contains('\n')
    }

    /// Sets the value at `pointer`, adding the key and any missing maps above it.
    pub(crate) fn set(&self, pointer: &str, value: &Value) -> Result<TextEdit, Refused> {
        let Some(parts) = pointer_parts(pointer) else {
            return refuse("That is not a JSON pointer.");
        };
        if parts.is_empty() {
            return refuse("The form does not replace the whole file.");
        }
        match walk(self.root, pointer) {
            Some(path) => self.replace(&path, &parts, value),
            None => {
                // Build the missing part as one value under the deepest key that exists.
                let mut have = parts.len() - 1;
                let mut v = value.clone();
                let mut wrap = parts[have].clone();
                loop {
                    let parent = join(&parts[..have]);
                    if let Some(path) = walk(self.root, &parent) {
                        return self.insert(&path, &wrap, &v);
                    }
                    if have == 0 {
                        return refuse("The file has no place for that.");
                    }
                    let mut m = serde_json::Map::new();
                    m.insert(wrap, v);
                    v = Value::Object(m);
                    have -= 1;
                    wrap = parts[have].clone();
                }
            }
        }
    }

    fn replace(
        &self,
        path: &[&Node],
        parts: &[String],
        value: &Value,
    ) -> Result<TextEdit, Refused> {
        self.locked(path)?;
        let node = path[path.len() - 1];
        let parent = path[path.len() - 2];
        let indent = line_indent(self.text, node.start);
        // A scalar or a flow value is replaced where it stands, unless a block value takes its place.
        let inline = !node.is_block()
            && (self.syntax == Syntax::Json || !is_container(value) || !parent.is_block());
        if inline {
            let pretty = self.syntax == Syntax::Json && is_container(value) && self.spread(parent);
            let text = if matches!(value, Value::Object(_) | Value::Array(_)) {
                flow(self.syntax, value, indent, self.step, pretty)
            } else {
                scalar(self.syntax, value)
            };
            return Ok(TextEdit {
                start: node.start,
                end: node.end,
                text,
            });
        }
        // A block value in YAML: rewrite from the end of its key to the end of its lines.
        let last = &parts[parts.len() - 1];
        let Some(entry) = parent.entries().iter().find(|e| &e.key == last) else {
            return refuse("The form changes values of keys only here.");
        };
        let key_col = column(self.text, entry.key_start);
        Ok(TextEdit {
            start: entry.key_end,
            end: node.end.max(entry.key_end),
            text: after_key(value, key_col, self.step),
        })
    }

    /// Adds `key: value` to the map at the end of `path`.
    fn insert(&self, path: &[&Node], key_name: &str, value: &Value) -> Result<TextEdit, Refused> {
        self.locked(path)?;
        let map = path[path.len() - 1];
        let Kind::Map {
            entries,
            flow: is_flow,
        } = &map.kind
        else {
            return refuse("That place in the file is not a map, so a key cannot be added to it.");
        };
        if *is_flow {
            let k = if self.syntax == Syntax::Json {
                serde_json::to_string(key_name).unwrap_or_default()
            } else {
                key(self.syntax, key_name)
            };
            return Ok(match entries.last() {
                Some(last) => {
                    let spread = self.spread(map);
                    let indent = if spread {
                        column(self.text, last.key_start)
                    } else {
                        0
                    };
                    let sep = if spread {
                        format!(",\n{}", " ".repeat(indent))
                    } else {
                        ", ".into()
                    };
                    TextEdit {
                        start: last.value.end,
                        end: last.value.end,
                        text: format!(
                            "{sep}{k}: {}",
                            flow(self.syntax, value, indent, self.step, spread)
                        ),
                    }
                }
                None => {
                    let base = line_indent(self.text, map.start);
                    let pretty = self.syntax == Syntax::Json && self.spread(path[0]);
                    let text = if pretty {
                        format!(
                            "{{\n{}{k}: {}\n{}}}",
                            " ".repeat(base + self.step),
                            flow(self.syntax, value, base + self.step, self.step, true),
                            " ".repeat(base)
                        )
                    } else {
                        format!(
                            "{{ {k}: {} }}",
                            flow(self.syntax, value, base, self.step, false)
                        )
                    };
                    TextEdit {
                        start: map.start,
                        end: map.end,
                        text,
                    }
                }
            });
        }
        let Some(first) = entries.first() else {
            return refuse("That map is empty.");
        };
        let col = column(self.text, first.key_start);
        let at = line_end(self.text, map.end);
        Ok(TextEdit {
            start: at,
            end: at,
            text: format!(
                "\n{}{}{}",
                " ".repeat(col),
                key(self.syntax, key_name),
                after_key(value, col, self.step)
            ),
        })
    }

    /// Appends `value` to the list at `pointer`, making the list when it is missing.
    pub(crate) fn push(&self, pointer: &str, value: &Value) -> Result<TextEdit, Refused> {
        let Some(path) = walk(self.root, pointer) else {
            return self.set(pointer, &Value::Array(vec![value.clone()]));
        };
        self.locked(&path)?;
        let list = path[path.len() - 1];
        let Kind::List {
            items,
            flow: is_flow,
        } = &list.kind
        else {
            return refuse("That place in the file is not a list.");
        };
        if *is_flow {
            return Ok(match items.last() {
                Some(last) => {
                    let spread = self.spread(list);
                    let indent = column(self.text, last.at);
                    let sep = if spread {
                        format!(",\n{}", " ".repeat(indent))
                    } else {
                        ", ".into()
                    };
                    TextEdit {
                        start: last.value.end,
                        end: last.value.end,
                        text: format!(
                            "{sep}{}",
                            flow(self.syntax, value, indent, self.step, false)
                        ),
                    }
                }
                None => TextEdit {
                    start: list.start,
                    end: list.end,
                    text: format!("[{}]", flow(self.syntax, value, 0, self.step, false)),
                },
            });
        }
        let Some(first) = items.first() else {
            return refuse("That list is empty.");
        };
        let col = column(self.text, first.at);
        let at = line_end(self.text, list.end);
        Ok(TextEdit {
            start: at,
            end: at,
            text: format!(
                "\n{}- {}",
                " ".repeat(col),
                item_text(value, col, self.step)
            ),
        })
    }

    /// Removes the key or list item at `pointer`. A map or list left empty becomes `{}` or `[]`.
    pub(crate) fn remove(&self, pointer: &str) -> Result<TextEdit, Refused> {
        let parts = pointer_parts(pointer).unwrap_or_default();
        let Some(path) = walk(self.root, pointer).filter(|p| p.len() >= 2) else {
            return refuse("That part of the file is not there any more.");
        };
        self.locked(&path)?;
        let parent = path[path.len() - 2];
        let last = &parts[parts.len() - 1];
        // (start of the removed part, end of its value, and the starts of all siblings)
        let (index, starts, ends): (usize, Vec<usize>, Vec<usize>) = match &parent.kind {
            Kind::Map { entries, .. } => (
                entries.iter().position(|e| &e.key == last).unwrap_or(0),
                entries.iter().map(|e| e.key_start).collect(),
                entries.iter().map(|e| e.value.end).collect(),
            ),
            Kind::List { items, .. } => (
                last.parse().unwrap_or(0),
                items.iter().map(|i| i.at).collect(),
                items.iter().map(|i| i.value.end).collect(),
            ),
            _ => return refuse("That part of the file is not there any more."),
        };
        let empty = if parent.is_map() { "{}" } else { "[]" };
        if starts.len() == 1 {
            if !parent.is_block() {
                return Ok(TextEdit {
                    start: parent.start,
                    end: parent.end,
                    text: empty.into(),
                });
            }
            // A block map or list with nothing left is written in flow style after its key.
            if path.len() < 3 {
                return refuse("The form does not empty the whole file.");
            }
            let owner = path[path.len() - 3];
            let name = &parts[parts.len() - 2];
            let Some(e) = owner.entries().iter().find(|e| &e.key == name) else {
                return refuse("The form changes values of keys only here.");
            };
            return Ok(TextEdit {
                start: e.key_end,
                end: parent.end,
                text: format!(": {empty}"),
            });
        }
        if !parent.is_block() {
            return Ok(if index > 0 {
                TextEdit {
                    start: ends[index - 1],
                    end: ends[index],
                    text: String::new(),
                }
            } else {
                TextEdit {
                    start: starts[0],
                    end: starts[1],
                    text: String::new(),
                }
            });
        }
        // Block style: the part's whole lines go, from its first line to the end of its last.
        let start = line_start(self.text, starts[index]);
        let end = if index + 1 < starts.len() {
            line_start(self.text, starts[index + 1])
        } else {
            let e = line_end(self.text, parent.end);
            // The last part takes the newline before it, so the file keeps its own ending.
            return Ok(TextEdit {
                start: start.saturating_sub(1),
                end: e,
                text: String::new(),
            });
        };
        Ok(TextEdit {
            start,
            end,
            text: String::new(),
        })
    }

    /// Renames the map key at `pointer`.
    pub(crate) fn rename(&self, pointer: &str, to: &str) -> Result<TextEdit, Refused> {
        let parts = pointer_parts(pointer).unwrap_or_default();
        let Some(path) = walk(self.root, pointer).filter(|p| p.len() >= 2) else {
            return refuse("That part of the file is not there any more.");
        };
        self.locked(&path)?;
        let parent = path[path.len() - 2];
        let last = &parts[parts.len() - 1];
        if parent.get(to).is_some() {
            return refuse(format!("There is already a key named {to}."));
        }
        let Some(e) = parent.entries().iter().find(|e| &e.key == last) else {
            return refuse("Only a key can be renamed.");
        };
        Ok(TextEdit {
            start: e.key_start,
            end: e.key_end,
            text: if self.syntax == Syntax::Json {
                serde_json::to_string(to).unwrap_or_default()
            } else {
                key(self.syntax, to)
            },
        })
    }
}

pub(crate) fn join(parts: &[String]) -> String {
    parts
        .iter()
        .map(|p| format!("/{}", super::spans::pointer_key(p)))
        .collect()
}

/// Several edits as one, so a single undo takes back the whole change. They must not overlap.
pub(crate) fn merge(text: &str, mut edits: Vec<TextEdit>) -> Result<TextEdit, Refused> {
    edits.sort_by_key(|e| (e.start, e.end));
    if edits.windows(2).any(|w| w[0].end > w[1].start) {
        return refuse("Those changes overlap.");
    }
    let (Some(first), Some(last)) = (edits.first(), edits.last()) else {
        return refuse("Nothing to change.");
    };
    let (start, end) = (first.start, last.end);
    let mut out = String::new();
    let mut at = start;
    for e in &edits {
        out.push_str(&text[at..e.start]);
        out.push_str(&e.text);
        at = e.end;
    }
    out.push_str(&text[at..end]);
    Ok(TextEdit {
        start,
        end,
        text: out,
    })
}

/// The text with the edit made.
pub fn apply(text: &str, e: &TextEdit) -> String {
    format!("{}{}{}", &text[..e.start], e.text, &text[e.end..])
}
