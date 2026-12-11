//! The model form (docs/design/spec-editor.md#structured-forms): what a JSON
//! Schema `model` doc defines, read as fields a form can show, and the text
//! edits a form change makes.
//!
//! The text stays the single truth. [`form`] reads it, [`edit`] answers one
//! change as one replacement of a range of the text, and the page applies that
//! replacement to its buffer, so typing and form changes share one undo
//! history. An edit touches only the bytes it changes: comments, key order and
//! quoting elsewhere are left as written. A part the edits cannot change
//! safely (a YAML alias, anchor, tag, merge key or a value over several lines)
//! is shown with the reason and left to Text mode.
//!
//! Every function here is pure and bounded by [`doc_read`](crate::doc_read)'s
//! limits, so the page runs it through wasm on each change.

pub(crate) mod check;
pub(crate) mod edit;
pub(crate) mod spans;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::doc_read::{MAX_NAME, ReadCode};
use crate::graph;
use crate::names::ItemId;

pub use check::{Linked, MAX_PROBLEMS, Problem, TYPES, relative, resolve};
use edit::{Doc, Refused, join, merge, refuse};
pub use edit::{TextEdit, apply};
use spans::{Kind, Node, Syntax, parse, pointer_key, pointer_parts, walk};

/// Keywords the form edits. Any other keyword is kept as written and listed as "not editable here".
const EDITED: [&str; 10] = [
    "type",
    "title",
    "description",
    "format",
    "enum",
    "$ref",
    "items",
    "properties",
    "required",
    "$schema",
];
const COMBOS: [&str; 3] = ["oneOf", "anyOf", "allOf"];
/// Most nodes in the reference graph.
pub const MAX_GRAPH_NODES: usize = 60;

const LOCK_BOOL: &str = "It is written as true or false, not as a map of keywords.";
const LOCK_TYPES: &str = "It allows more than one type. Change that in Text mode.";
const LOCK_ENUM: &str = "Its allowed values are not all plain values.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Form {
    /// `json` or `yaml`.
    pub syntax: &'static str,
    /// The table that holds named definitions: `$defs`, or `definitions` in a file that uses it.
    pub defs_table: &'static str,
    /// The root schema first, then each named definition in file order.
    pub schemas: Vec<SchemaForm>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SchemaForm {
    pub name: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub fields: Vec<Field>,
    pub combos: Vec<Combo>,
    /// Keywords present that the form keeps but does not edit.
    pub kept: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Field {
    pub name: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    pub required: bool,
    /// The type, or the types joined with " or " when there are several (then `type_lock` says why it is not editable).
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_lock: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(rename = "enum", skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enum_lock: Option<&'static str>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items_ref: Option<String>,
    pub kept: Vec<String>,
}

/// A `oneOf`, `anyOf` or `allOf` list of a schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Combo {
    pub keyword: String,
    pub pointer: String,
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub pointer: String,
    /// The member's `$ref`, its `type`, or "inline schema".
    pub label: String,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// One change a form makes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// Sets the value at a pointer, adding the key (and maps above it) when missing.
    Set { pointer: String, value: Value },
    /// Removes a key or a list item.
    Remove { pointer: String },
    /// Appends to a list, making it when missing.
    Push { pointer: String, value: Value },
    AddField {
        schema: String,
        name: String,
        #[serde(rename = "type")]
        kind: String,
    },
    /// Removes a property and takes it out of `required`.
    RemoveField { schema: String, name: String },
    /// Renames a property, and its entry in `required`.
    RenameField {
        schema: String,
        from: String,
        to: String,
    },
    Required {
        schema: String,
        name: String,
        on: bool,
    },
    AddDef {
        name: String,
        #[serde(rename = "type")]
        kind: String,
    },
}

fn syntax_name(s: Syntax) -> &'static str {
    match s {
        Syntax::Json => "json",
        Syntax::Yaml => "yaml",
    }
}

fn text_of(n: Option<&Node>) -> Option<String> {
    n.and_then(Node::as_str).map(str::to_owned)
}

fn kept(node: &Node, extra: &[&str]) -> Vec<String> {
    node.entries()
        .iter()
        .map(|e| e.key.clone())
        .filter(|k| !EDITED.contains(&k.as_str()) && !extra.contains(&k.as_str()))
        .collect()
}

fn field(
    name: &str,
    pointer: String,
    node: &Node,
    required: bool,
    above: Option<&'static str>,
) -> Field {
    let mut f = Field {
        name: name.to_owned(),
        pointer,
        lock: above.or(node.lock),
        required,
        kind: None,
        type_lock: None,
        description: None,
        format: None,
        choices: None,
        enum_lock: None,
        reference: None,
        items_type: None,
        items_ref: None,
        kept: Vec::new(),
    };
    if !node.is_map() {
        f.lock = f.lock.or(Some(LOCK_BOOL));
        return f;
    }
    match node.get("type") {
        Some(t) if t.as_str().is_some() => {
            f.kind = text_of(Some(t));
            f.type_lock = t.lock;
        }
        Some(t) => {
            let names: Vec<&str> = t.items().iter().filter_map(|i| i.value.as_str()).collect();
            f.kind = (!names.is_empty()).then(|| names.join(" or "));
            f.type_lock = Some(LOCK_TYPES);
        }
        None => {}
    }
    f.description = text_of(node.get("description"));
    f.format = text_of(node.get("format"));
    f.reference = text_of(node.get("$ref"));
    if let Some(e) = node.get("enum") {
        let vals: Vec<Option<&str>> = e.items().iter().map(|i| i.value.as_str()).collect();
        if vals.iter().all(Option::is_some) && matches!(e.kind, Kind::List { .. }) {
            f.choices = Some(vals.into_iter().flatten().map(str::to_owned).collect());
        } else {
            f.enum_lock = Some(LOCK_ENUM);
        }
        f.enum_lock = f.enum_lock.or(e.lock);
    }
    if let Some(items) = node.get("items") {
        f.items_type = text_of(items.get("type"));
        f.items_ref = text_of(items.get("$ref"));
    }
    f.kept = kept(node, &[]);
    f
}

fn schema(name: &str, pointer: String, node: &Node, above: Option<&'static str>) -> SchemaForm {
    let lock = above
        .or(node.lock)
        .or((!node.is_map()).then_some(LOCK_BOOL));
    let props = node.get("properties");
    let required: Vec<&str> = node
        .get("required")
        .map(|r| r.items().iter().filter_map(|i| i.value.as_str()).collect())
        .unwrap_or_default();
    let props_lock = lock.or(props.and_then(|p| p.lock));
    let fields = props
        .map(|p| {
            p.entries()
                .iter()
                .map(|e| {
                    field(
                        &e.key,
                        format!("{pointer}/properties/{}", pointer_key(&e.key)),
                        &e.value,
                        required.contains(&e.key.as_str()),
                        props_lock,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let combos = COMBOS
        .iter()
        .filter_map(|k| {
            let list = node.get(k)?;
            let at = format!("{pointer}/{k}");
            Some(Combo {
                keyword: (*k).to_owned(),
                members: list
                    .items()
                    .iter()
                    .enumerate()
                    .map(|(i, it)| {
                        let reference = text_of(it.value.get("$ref"));
                        Member {
                            pointer: format!("{at}/{i}"),
                            label: reference
                                .clone()
                                .or_else(|| text_of(it.value.get("type")))
                                .unwrap_or_else(|| "inline schema".into()),
                            reference,
                        }
                    })
                    .collect(),
                pointer: at,
            })
        })
        .collect();
    let table_keys: &[&str] = if pointer.is_empty() {
        &["$defs", "definitions"]
    } else {
        &[]
    };
    let mut extra: Vec<&str> = COMBOS.to_vec();
    extra.extend_from_slice(table_keys);
    SchemaForm {
        name: name.to_owned(),
        lock,
        kind: text_of(node.get("type")),
        title: text_of(node.get("title")),
        description: text_of(node.get("description")),
        fields,
        combos,
        kept: kept(node, &extra),
        pointer,
    }
}

fn read(path: &str, text: &str) -> Result<(Syntax, Node), ReadCode> {
    let syntax = Syntax::of(path);
    Ok((syntax, parse(syntax, text)?))
}

/// The form for a model doc's text.
pub fn form(path: &str, text: &str) -> Result<Form, ReadCode> {
    let (syntax, root) = read(path, text)?;
    let defs_table = if root.get("$defs").is_none() && root.get("definitions").is_some() {
        "definitions"
    } else {
        "$defs"
    };
    let mut schemas = vec![schema("Root", String::new(), &root, None)];
    if let Some(defs) = root.get(defs_table) {
        let above = root.lock.or(defs.lock);
        for e in defs.entries() {
            schemas.push(schema(
                &e.key,
                format!("/{defs_table}/{}", pointer_key(&e.key)),
                &e.value,
                above,
            ));
        }
    }
    Ok(Form {
        syntax: syntax_name(syntax),
        defs_table,
        schemas,
    })
}

/// What is wrong with the text, for the keywords the form edits. A file that
/// does not parse gives one problem naming the read code.
pub fn problems(path: &str, text: &str, linked: &[Linked]) -> Vec<Problem> {
    match read(path, text) {
        Ok((_, root)) => {
            let mut c = check::Check::new(&root, path, linked);
            c.run();
            c.out
        }
        Err(code) => vec![Problem {
            pointer: String::new(),
            at: 0,
            message: match code {
                ReadCode::TooLarge => "The file is too large for the form to read.".into(),
                ReadCode::TooDeep => "The file is nested too deeply for the form to read.".into(),
                ReadCode::NotText => "The file is not text.".into(),
                _ => "The file does not parse, so the form cannot read it.".into(),
            },
            link: None,
        }],
    }
}

fn name_ok(name: &str) -> Result<(), Refused> {
    if name.trim().is_empty() || name.trim() != name {
        return refuse("A name cannot be empty or start or end with a space.");
    }
    if name.len() > MAX_NAME || name.chars().any(char::is_control) {
        return refuse(format!(
            "A name is at most {MAX_NAME} bytes, with no control characters."
        ));
    }
    Ok(())
}

fn type_ok(kind: &str) -> Result<(), Refused> {
    if TYPES.contains(&kind) {
        Ok(())
    } else {
        refuse(format!("{kind} is not a JSON Schema type."))
    }
}

fn type_value(kind: &str) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("type".into(), Value::String(kind.into()));
    Value::Object(m)
}

/// The one replacement of the text that makes `change`. It is refused, with a
/// reason, when the part is locked, missing, or the result would not parse.
pub fn edit(path: &str, text: &str, change: &Edit) -> Result<TextEdit, String> {
    let (syntax, root) = read(path, text).map_err(|_| {
        "The file does not parse, so the form cannot change it. Fix it in Text mode first."
            .to_owned()
    })?;
    let doc = Doc {
        text,
        syntax,
        root: &root,
        step: edit::step(text),
    };
    let out = make(&doc, change).map_err(|Refused(why)| why)?;
    // The result must still read as the same kind of file, or the change is not made.
    if parse(syntax, &apply(text, &out)).is_err() {
        return Err("That change would leave the file unreadable, so it was not made. Make it in Text mode.".into());
    }
    Ok(out)
}

fn required_list<'a>(root: &'a Node, schema: &str) -> Vec<&'a str> {
    walk(root, &format!("{schema}/required"))
        .and_then(|p| p.last().copied())
        .map(|r| r.items().iter().filter_map(|i| i.value.as_str()).collect())
        .unwrap_or_default()
}

fn make(doc: &Doc<'_>, change: &Edit) -> Result<TextEdit, Refused> {
    match change {
        Edit::Set { pointer, value } => doc.set(pointer, value),
        Edit::Remove { pointer } => doc.remove(pointer),
        Edit::Push { pointer, value } => doc.push(pointer, value),
        Edit::AddField { schema, name, kind } => {
            name_ok(name)?;
            type_ok(kind)?;
            let at = format!("{schema}/properties/{}", pointer_key(name));
            if walk(doc.root, &at).is_some() {
                return refuse(format!("There is already a field named {name}."));
            }
            doc.set(&at, &type_value(kind))
        }
        Edit::AddDef { name, kind } => {
            name_ok(name)?;
            type_ok(kind)?;
            let table = if doc.root.get("$defs").is_none() && doc.root.get("definitions").is_some()
            {
                "definitions"
            } else {
                "$defs"
            };
            let at = format!("/{table}/{}", pointer_key(name));
            if walk(doc.root, &at).is_some() {
                return refuse(format!("There is already a definition named {name}."));
            }
            doc.set(&at, &type_value(kind))
        }
        Edit::RemoveField { schema, name } => {
            let mut edits =
                vec![doc.remove(&format!("{schema}/properties/{}", pointer_key(name)))?];
            let req = required_list(doc.root, schema);
            if let Some(i) = req.iter().position(|r| r == name) {
                edits.push(if req.len() == 1 {
                    doc.remove(&format!("{schema}/required"))?
                } else {
                    doc.remove(&format!("{schema}/required/{i}"))?
                });
            }
            merge(doc.text, edits)
        }
        Edit::RenameField { schema, from, to } => {
            name_ok(to)?;
            let mut edits =
                vec![doc.rename(&format!("{schema}/properties/{}", pointer_key(from)), to)?];
            if let Some(i) = required_list(doc.root, schema)
                .iter()
                .position(|r| r == from)
            {
                edits.push(doc.set(
                    &format!("{schema}/required/{i}"),
                    &Value::String(to.clone()),
                )?);
            }
            merge(doc.text, edits)
        }
        Edit::Required { schema, name, on } => {
            let req = required_list(doc.root, schema);
            let at = format!("{schema}/required");
            match (on, req.iter().position(|r| r == name)) {
                (true, Some(_)) | (false, None) => refuse("Nothing to change."),
                (true, None) => doc.push(&at, &Value::String(name.clone())),
                (false, Some(_)) if req.len() == 1 => doc.remove(&at),
                (false, Some(i)) => doc.remove(&format!("{at}/{i}")),
            }
        }
    }
}

/// The model's reference graph: its schemas and the files and definitions they
/// refer to, placed by the dependency graph's layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefGraph {
    pub nodes: Vec<RefNode>,
    /// `(from, to)` indexes into `nodes`: `from` refers to `to`.
    pub edges: Vec<(usize, usize)>,
    pub columns: u32,
    pub rows: u32,
    /// References past [`MAX_GRAPH_NODES`] that were left out.
    pub omitted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefNode {
    pub label: String,
    /// A schema in another file.
    pub external: bool,
    pub col: u32,
    pub row: u32,
}

pub fn ref_graph(path: &str, text: &str) -> Result<RefGraph, ReadCode> {
    let (_, root) = read(path, text)?;
    let f = form(path, text)?;
    let mut labels: Vec<(String, bool)> =
        f.schemas.iter().map(|s| (s.name.clone(), false)).collect();
    let mut index: BTreeMap<String, usize> = f
        .schemas
        .iter()
        .enumerate()
        .map(|(i, s)| (s.pointer.clone(), i))
        .collect();
    let mut edges = Vec::new();
    let mut omitted = 0;
    // Each $ref, with the top-level schema it sits in.
    let mut stack: Vec<(&Node, String)> = vec![(&root, String::new())];
    let mut visits = 0;
    while let Some((n, at)) = stack.pop() {
        visits += 1;
        if visits > 20_000 {
            break;
        }
        for e in n.entries() {
            let p = format!("{at}/{}", pointer_key(&e.key));
            if e.key == "$ref"
                && let Some(r) = e.value.as_str()
            {
                let owner = owner_of(&at, f.defs_table);
                let Some(&from) = index.get(&owner) else {
                    continue;
                };
                let (file, frag) = r.split_once('#').unwrap_or((r, ""));
                let key = if file.is_empty() {
                    frag.to_owned()
                } else {
                    format!(
                        "{}#{frag}",
                        resolve(path, file).unwrap_or_else(|| file.to_owned())
                    )
                };
                let to = match index.get(&key) {
                    Some(&i) => i,
                    None if labels.len() < MAX_GRAPH_NODES => {
                        let label = if file.is_empty() {
                            frag.rsplit('/').next().unwrap_or(frag).to_owned()
                        } else {
                            let d = frag.rsplit('/').next().filter(|d| !d.is_empty());
                            match d {
                                Some(d) if frag.contains('/') => format!("{file} {d}"),
                                _ => file.to_owned(),
                            }
                        };
                        labels.push((label, !file.is_empty()));
                        index.insert(key, labels.len() - 1);
                        labels.len() - 1
                    }
                    None => {
                        omitted += 1;
                        continue;
                    }
                };
                if from != to && !edges.contains(&(from, to)) {
                    edges.push((from, to));
                }
            } else {
                stack.push((&e.value, p));
            }
        }
        for (i, it) in n.items().iter().enumerate() {
            stack.push((&it.value, format!("{at}/{i}")));
        }
    }
    let ids: Vec<ItemId> = (0..labels.len())
        .map(|i| ItemId::new(format!("n{i}")).expect("a valid id"))
        .collect();
    // The layout puts a prerequisite left of what waits on it: a referenced schema comes first.
    let links: Vec<(ItemId, ItemId)> = edges
        .iter()
        .map(|&(a, b)| (ids[b].clone(), ids[a].clone()))
        .collect();
    let layout = graph::layout(&ids, &links);
    let nodes = labels
        .into_iter()
        .zip(&ids)
        .map(|((label, external), id)| {
            let cell = layout
                .cells
                .get(id)
                .copied()
                .unwrap_or(graph::Cell { col: 0, row: 0 });
            RefNode {
                label,
                external,
                col: cell.col,
                row: cell.row,
            }
        })
        .collect();
    Ok(RefGraph {
        nodes,
        edges,
        columns: layout.columns,
        rows: layout.rows,
        omitted,
    })
}

/// The pointer of the top-level schema that `at` sits in: the root or one named definition.
fn owner_of(at: &str, table: &str) -> String {
    let parts = pointer_parts(at).unwrap_or_default();
    if parts.len() >= 2 && parts[0] == table {
        join(&parts[..2])
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests;
