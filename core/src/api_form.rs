//! The API form (docs/design/spec-editor.md#structured-forms): what an OpenAPI
//! 3.x `api` doc defines, read as paths, operations, parameters, bodies and
//! responses a form can show, the text edits a form change makes, and the
//! endpoint preview with the rels the fold would derive from the text.
//!
//! It is built on the model form's parts: the same span-keeping parser, the
//! same edits that replace only the bytes they change, and the same JSON
//! Schema check for the schemas an operation carries. The text stays the single
//! truth: [`form`] reads it, [`edit`] answers one change as one replacement of
//! a range of it, and the page applies that to its buffer. Servers, security
//! and webhooks are shown and kept as written. A part the edits cannot change
//! safely (a YAML alias, anchor, tag, merge key or a value over several lines)
//! is shown with the reason and left to Text mode.
//!
//! [`preview`] summarizes the text with [`summarize`], the function ingest
//! runs to write a `doc_read`, and derives rels from that summary with
//! [`summary_rels`], the function the fold derives with, so a preview of an
//! unsaved edit shows what the fold makes once the edit is merged and read.

mod check;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::doc_read::{MAX_DEFS, MAX_NAME, MAX_REF, METHODS, ReadCode, summarize};
use crate::model_form::check::{Linked, Problem, TYPES};
use crate::model_form::edit::{Doc, Refused, refuse, step};
use crate::model_form::spans::{Kind, Node, Syntax, parse, pointer_key, walk};
use crate::model_form::{TextEdit, apply};
use crate::work::DocKind;
use crate::work_fold::{DerivedRel, summary_rels};

/// Where a parameter may be.
pub const LOCATIONS: [&str; 4] = ["query", "header", "path", "cookie"];
/// Most lines shown for one of servers, security or webhooks.
const MAX_SHOWN: usize = 20;
/// Longest line shown for one of them, in characters.
const MAX_SHOWN_LINE: usize = 200;
/// Most unlinked files the preview lists, as the feature's page does.
const MAX_UNLINKED: usize = 100;
/// Most property names a schema lists in the form.
const MAX_FIELD_NAMES: usize = 20;

const LOCK_SHAPE: &str = "It is not written as a map, so the form cannot read it.";
const LOCK_PATH_REF: &str = "It refers to a path item elsewhere. Change it in Text mode.";
const LOCK_REPLACE: &str = "It has fields or keywords of its own. Change it in Text mode, or move it to a model file and refer to that.";
/// The keywords a schema may have when the form swaps it for a `$ref` or a type.
const REPLACEABLE: [&str; 5] = ["$ref", "type", "items", "format", "description"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiForm {
    /// `json` or `yaml`.
    pub syntax: &'static str,
    /// The `openapi` version as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `info.title`, shown and not edited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Why the paths are left to Text mode, when they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    pub paths: Vec<PathForm>,
    /// Servers, security and webhooks: shown and kept, not edited.
    pub shown: Vec<Shown>,
    /// Other top-level keys, kept as written.
    pub kept: Vec<String>,
    /// The names in `components/schemas`, which a schema here may refer to.
    pub schemas: Vec<String>,
}

/// A part of the file the form shows and keeps but does not edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub key: String,
    pub lines: Vec<String>,
    /// Lines past [`MAX_SHOWN`] that are not listed.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathForm {
    pub path: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    /// Parameters every operation of the path shares.
    pub params: Vec<Param>,
    pub ops: Vec<Operation>,
    pub kept: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// The method as written, in lower case: `get`.
    pub method: String,
    /// The summary key: `GET /orders/{id}`.
    pub key: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(rename = "operationId", skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Text keywords the form leaves to Text mode, with the reason.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub locked: BTreeMap<String, &'static str>,
    pub params: Vec<Param>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    pub responses: Vec<Response>,
    pub kept: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Param {
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    /// A parameter written as a `$ref` to one defined elsewhere.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub locked: BTreeMap<String, &'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Schema>,
    pub kept: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Body {
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub locked: BTreeMap<String, &'static str>,
    pub content: Vec<Media>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Response {
    /// `200`, `2XX` or `default`.
    pub status: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub locked: BTreeMap<String, &'static str>,
    pub content: Vec<Media>,
}

/// One media type of a body or response, with its schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Media {
    pub media: String,
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Schema>,
}

/// A schema an operation carries: a `$ref` to a model, or written inline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Schema {
    pub pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<&'static str>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The type, or the types joined with " or ".
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Set when the type is a list of types, which the form does not change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_lock: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items_ref: Option<String>,
    /// The names of an inline object's properties, at most [`MAX_FIELD_NAMES`].
    pub fields: Vec<String>,
    /// Why the form will not swap this schema for a `$ref` or a type, when it will not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace_lock: Option<&'static str>,
}

/// One change an API form makes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ApiEdit {
    /// Sets the value at a pointer, adding the key (and maps above it) when missing.
    Set {
        pointer: String,
        value: Value,
    },
    /// Removes a key or a list item.
    Remove {
        pointer: String,
    },
    /// Adds an operation, and its path when the path is new.
    AddOperation {
        path: String,
        method: String,
    },
    /// Removes an operation, and its path when nothing else is left in it.
    RemoveOperation {
        path: String,
        method: String,
    },
    RenamePath {
        from: String,
        to: String,
    },
    /// Adds a parameter to the path item or operation at `at`.
    AddParameter {
        at: String,
        name: String,
        #[serde(rename = "in")]
        location: String,
    },
    /// Adds a response to the operation at `at`.
    AddResponse {
        at: String,
        status: String,
    },
    /// Adds a request body to the operation at `at`.
    AddBody {
        at: String,
        media: String,
    },
    /// Adds a media type to the body or response at `at`.
    AddContent {
        at: String,
        media: String,
    },
    /// Makes the schema at `pointer` a `$ref`, or a plain type, or takes it away when neither is given.
    Schema {
        pointer: String,
        #[serde(rename = "ref", default)]
        reference: Option<String>,
        #[serde(rename = "type", default)]
        kind: Option<String>,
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

fn is_true(n: Option<&Node>) -> bool {
    matches!(
        n.map(|n| &n.kind),
        Some(Kind::Scalar { text, quoted: false }) if text == "true"
    )
}

fn kept(node: &Node, edited: &[&str]) -> Vec<String> {
    node.entries()
        .iter()
        .map(|e| e.key.clone())
        .filter(|k| !edited.contains(&k.as_str()))
        .collect()
}

/// The locks of the text keywords `keys` of `node` that are present.
fn locks(node: &Node, keys: &[&str]) -> BTreeMap<String, &'static str> {
    keys.iter()
        .filter_map(|k| {
            let lock = node.get(k)?.lock?;
            Some(((*k).to_owned(), lock))
        })
        .collect()
}

/// The lock of a node a map is expected at.
fn map_lock(node: &Node, above: Option<&'static str>) -> Option<&'static str> {
    above
        .or(node.lock)
        .or((!node.is_map()).then_some(LOCK_SHAPE))
}

fn schema(pointer: String, node: &Node, above: Option<&'static str>) -> Schema {
    let lock = above.or(node.lock);
    if !node.is_map() {
        return Schema {
            pointer,
            lock: lock.or(Some(
                "It is written as true or false, not as a map of keywords.",
            )),
            reference: None,
            kind: None,
            type_lock: None,
            items_type: None,
            items_ref: None,
            fields: Vec::new(),
            replace_lock: None,
        };
    }
    let (kind, type_lock) = match node.get("type") {
        Some(t) if t.as_str().is_some() => (text_of(Some(t)), t.lock),
        Some(t) => {
            let names: Vec<&str> = t.items().iter().filter_map(|i| i.value.as_str()).collect();
            (
                (!names.is_empty()).then(|| names.join(" or ")),
                Some("It allows more than one type. Change that in Text mode."),
            )
        }
        None => (None, None),
    };
    let items = node.get("items");
    Schema {
        lock,
        reference: text_of(node.get("$ref")),
        kind,
        type_lock,
        items_type: text_of(items.and_then(|i| i.get("type"))),
        items_ref: text_of(items.and_then(|i| i.get("$ref"))),
        fields: node
            .get("properties")
            .map(|p| {
                p.entries()
                    .iter()
                    .take(MAX_FIELD_NAMES)
                    .map(|e| e.key.clone())
                    .collect()
            })
            .unwrap_or_default(),
        replace_lock: node
            .entries()
            .iter()
            .any(|e| !REPLACEABLE.contains(&e.key.as_str()))
            .then_some(LOCK_REPLACE),
        pointer,
    }
}

fn content(at: &str, node: &Node, above: Option<&'static str>) -> Vec<Media> {
    let Some(c) = node.get("content") else {
        return Vec::new();
    };
    let lock = map_lock(c, above);
    c.entries()
        .iter()
        .map(|e| {
            let pointer = format!("{at}/content/{}", pointer_key(&e.key));
            let lock = map_lock(&e.value, lock);
            Media {
                media: e.key.clone(),
                schema: e
                    .value
                    .get("schema")
                    .map(|s| schema(format!("{pointer}/schema"), s, lock)),
                lock,
                pointer,
            }
        })
        .collect()
}

fn param(pointer: String, node: &Node, above: Option<&'static str>) -> Param {
    let lock = map_lock(node, above);
    Param {
        lock,
        reference: text_of(node.get("$ref")),
        name: text_of(node.get("name")),
        location: text_of(node.get("in")),
        required: is_true(node.get("required")),
        description: text_of(node.get("description")),
        locked: locks(node, &["name", "in", "required", "description"]),
        schema: node
            .get("schema")
            .map(|s| schema(format!("{pointer}/schema"), s, lock)),
        kept: kept(
            node,
            &["$ref", "name", "in", "required", "description", "schema"],
        ),
        pointer,
    }
}

fn params(at: &str, node: &Node, above: Option<&'static str>) -> Vec<Param> {
    let Some(list) = node.get("parameters") else {
        return Vec::new();
    };
    let lock = above.or(list.lock);
    list.items()
        .iter()
        .enumerate()
        .map(|(i, it)| param(format!("{at}/parameters/{i}"), &it.value, lock))
        .collect()
}

fn operation(
    route: &str,
    method: &str,
    pointer: String,
    node: &Node,
    above: Option<&'static str>,
) -> Operation {
    let lock = map_lock(node, above);
    let body = node.get("requestBody").map(|b| {
        let at = format!("{pointer}/requestBody");
        let block = map_lock(b, lock);
        Body {
            lock: block,
            reference: text_of(b.get("$ref")),
            required: is_true(b.get("required")),
            description: text_of(b.get("description")),
            locked: locks(b, &["required", "description"]),
            content: content(&at, b, block),
            pointer: at,
        }
    });
    let responses = node
        .get("responses")
        .map(|r| {
            let rlock = map_lock(r, lock);
            r.entries()
                .iter()
                .map(|e| {
                    let at = format!("{pointer}/responses/{}", pointer_key(&e.key));
                    let elock = map_lock(&e.value, rlock);
                    Response {
                        status: e.key.clone(),
                        lock: elock,
                        reference: text_of(e.value.get("$ref")),
                        description: text_of(e.value.get("description")),
                        locked: locks(&e.value, &["description"]),
                        content: content(&at, &e.value, elock),
                        pointer: at,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Operation {
        method: method.to_owned(),
        key: format!("{} {route}", method.to_ascii_uppercase()),
        lock,
        summary: text_of(node.get("summary")),
        operation_id: text_of(node.get("operationId")),
        description: text_of(node.get("description")),
        locked: locks(node, &["summary", "operationId", "description"]),
        params: params(&pointer, node, lock),
        body,
        responses,
        kept: kept(
            node,
            &[
                "summary",
                "operationId",
                "description",
                "parameters",
                "requestBody",
                "responses",
            ],
        ),
        pointer,
    }
}

fn clip(s: &str) -> String {
    if s.chars().count() > MAX_SHOWN_LINE {
        let cut: String = s.chars().take(MAX_SHOWN_LINE - 1).collect();
        format!("{cut}…")
    } else {
        s.to_owned()
    }
}

/// The lines the form shows for servers, security or webhooks.
fn shown(key: &str, node: &Node) -> Shown {
    let lines: Vec<String> = match key {
        "servers" => node
            .items()
            .iter()
            .map(|i| {
                let url = text_of(i.value.get("url")).unwrap_or_else(|| "(no url)".into());
                match text_of(i.value.get("description")) {
                    Some(d) => format!("{url}: {d}"),
                    None => url,
                }
            })
            .collect(),
        "security" => node
            .items()
            .iter()
            .map(|i| {
                let names: Vec<&str> = i.value.entries().iter().map(|e| e.key.as_str()).collect();
                if names.is_empty() {
                    "no sign-in needed".into()
                } else {
                    names.join(" and ")
                }
            })
            .collect(),
        _ => node
            .entries()
            .iter()
            .map(|e| {
                let methods: Vec<String> = e
                    .value
                    .entries()
                    .iter()
                    .filter(|m| METHODS.contains(&m.key.as_str()))
                    .map(|m| m.key.to_ascii_uppercase())
                    .collect();
                if methods.is_empty() {
                    e.key.clone()
                } else {
                    format!("{}: {}", e.key, methods.join(", "))
                }
            })
            .collect(),
    };
    Shown {
        key: key.to_owned(),
        more: lines.len().saturating_sub(MAX_SHOWN),
        lines: lines.iter().take(MAX_SHOWN).map(|l| clip(l)).collect(),
    }
}

fn read(path: &str, text: &str) -> Result<(Syntax, Node), ReadCode> {
    let syntax = Syntax::of(path);
    Ok((syntax, parse(syntax, text)?))
}

/// The form for an api doc's text.
pub fn form(path: &str, text: &str) -> Result<ApiForm, ReadCode> {
    let (syntax, root) = read(path, text)?;
    let top = root.lock.or((!root.is_map()).then_some(LOCK_SHAPE));
    let paths_node = root.get("paths");
    let lock = paths_node.map_or(top, |p| map_lock(p, top));
    let paths = paths_node
        .map(|p| {
            p.entries()
                .iter()
                .map(|e| {
                    let pointer = format!("/paths/{}", pointer_key(&e.key));
                    let item = &e.value;
                    let lock = map_lock(item, lock)
                        .or(item.get("$ref").is_some().then_some(LOCK_PATH_REF));
                    let ops = METHODS
                        .iter()
                        .filter_map(|m| {
                            let op = item.get(m)?;
                            Some(operation(&e.key, m, format!("{pointer}/{m}"), op, lock))
                        })
                        .collect();
                    let mut edited: Vec<&str> = METHODS.to_vec();
                    edited.push("parameters");
                    PathForm {
                        path: e.key.clone(),
                        lock,
                        params: params(&pointer, item, lock),
                        ops,
                        kept: kept(item, &edited),
                        pointer,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let shown_keys = ["servers", "security", "webhooks"];
    Ok(ApiForm {
        syntax: syntax_name(syntax),
        version: text_of(root.get("openapi")),
        title: text_of(root.get("info").and_then(|i| i.get("title"))),
        lock,
        paths,
        shown: shown_keys
            .iter()
            .filter_map(|k| Some(shown(k, root.get(k)?)))
            .collect(),
        kept: kept(
            &root,
            &[
                "openapi", "info", "paths", "servers", "security", "webhooks",
            ],
        ),
        schemas: root
            .get("components")
            .and_then(|c| c.get("schemas"))
            .map(|s| {
                s.entries()
                    .iter()
                    .take(MAX_DEFS)
                    .map(|e| e.key.clone())
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// What is wrong with the text, for the parts the form edits: the version,
/// paths, operations, parameters, bodies, responses and their schemas. A file
/// that does not parse gives one problem naming the read code.
pub fn problems(path: &str, text: &str, linked: &[Linked]) -> Vec<Problem> {
    match read(path, text) {
        Ok((_, root)) => {
            let mut c = crate::model_form::check::Check::new(&root, path, linked);
            check::run(&mut c);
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

fn path_ok(path: &str) -> Result<(), Refused> {
    if !path.starts_with('/') {
        return refuse("A path starts with /, as in /orders/{id}.");
    }
    if path.len() + 8 > MAX_NAME || path.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return refuse(format!(
            "A path is at most {} bytes, with no spaces or control characters.",
            MAX_NAME - 8
        ));
    }
    Ok(())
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

/// Whether `s` is a response status: a code from 100 to 599, a range such as `2XX`, or `default`.
pub fn status_ok(s: &str) -> bool {
    let b = s.as_bytes();
    s == "default"
        || (b.len() == 3
            && (b'1'..=b'5').contains(&b[0])
            && (b[1..].iter().all(u8::is_ascii_digit) || &b[1..] == b"XX"))
}

fn media_ok(media: &str) -> Result<(), Refused> {
    let ok = media.len() <= MAX_NAME
        && media
            .split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        && !media.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        Ok(())
    } else {
        refuse("A media type is written like application/json.")
    }
}

fn ref_ok(r: &str) -> Result<(), Refused> {
    let (file, _) = r.split_once('#').unwrap_or((r, ""));
    let first = file.split('/').next().unwrap_or("");
    if r.is_empty()
        || r.len() > MAX_REF
        || r.chars().any(|c| c.is_control() || c.is_whitespace())
        || file.starts_with('/')
        || file.contains('\\')
        || first.contains(':')
    {
        return refuse(
            "A $ref here is a file in the repo, or a #/ pointer in this file. KBL never follows a URL.",
        );
    }
    Ok(())
}

/// The words a new response starts with, for the person to change.
fn describe(status: &str) -> &'static str {
    match status {
        "200" => "OK",
        "201" => "Created",
        "202" => "Accepted",
        "204" => "No content",
        "400" => "Bad request",
        "401" => "Not signed in",
        "403" => "Not allowed",
        "404" => "Not found",
        "409" => "Conflict",
        "422" => "The request was not valid",
        "500" => "Server error",
        "default" => "Unexpected error",
        _ => "Response",
    }
}

fn map(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect::<Map<String, Value>>(),
    )
}

fn object_schema() -> Value {
    map([("schema", map([("type", Value::String("object".into()))]))])
}

fn path_pointer(path: &str) -> String {
    format!("/paths/{}", pointer_key(path))
}

/// The one replacement of the text that makes `change`. It is refused, with a
/// reason, when the part is locked, missing, or the result would not parse.
pub fn edit(path: &str, text: &str, change: &ApiEdit) -> Result<TextEdit, String> {
    let (syntax, root) = read(path, text).map_err(|_| {
        "The file does not parse, so the form cannot change it. Fix it in Text mode first."
            .to_owned()
    })?;
    let doc = Doc {
        text,
        syntax,
        root: &root,
        step: step(text),
    };
    let out = make(&doc, change).map_err(|Refused(why)| why)?;
    // The result must still read as the same kind of file, or the change is not made.
    if parse(syntax, &apply(text, &out)).is_err() {
        return Err("That change would leave the file unreadable, so it was not made. Make it in Text mode.".into());
    }
    Ok(out)
}

/// The map at `at`, which must be there and not be a `$ref`.
fn target<'a>(doc: &'a Doc<'_>, at: &str) -> Result<&'a Node, Refused> {
    let Some(node) = walk(doc.root, at).and_then(|p| p.last().copied()) else {
        return refuse("That part of the file is not there any more.");
    };
    if !node.is_map() {
        return refuse("That part of the file is not a map, so the form cannot add to it.");
    }
    if node.get("$ref").is_some() {
        return refuse(
            "That part refers to one defined elsewhere. Change it there, or in Text mode.",
        );
    }
    Ok(node)
}

fn make(doc: &Doc<'_>, change: &ApiEdit) -> Result<TextEdit, Refused> {
    match change {
        ApiEdit::Set { pointer, value } => doc.set(pointer, value),
        ApiEdit::Remove { pointer } => doc.remove(pointer),
        ApiEdit::AddOperation { path, method } => {
            path_ok(path)?;
            if !METHODS.contains(&method.as_str()) {
                return refuse(format!("{method} is not an HTTP method the file can hold."));
            }
            let at = format!("{}/{method}", path_pointer(path));
            if walk(doc.root, &at).is_some() {
                return refuse(format!(
                    "There is already a {} {path}.",
                    method.to_ascii_uppercase()
                ));
            }
            let ok = map([("description", Value::String(describe("200").into()))]);
            doc.set(&at, &map([("responses", map([("200", ok)]))]))
        }
        ApiEdit::RemoveOperation { path, method } => {
            let item = path_pointer(path);
            let Some(node) = walk(doc.root, &item).and_then(|p| p.last().copied()) else {
                return refuse("That path is not there any more.");
            };
            // The last thing in a path takes the path with it.
            if node.entries().len() == 1 && node.get(method).is_some() {
                doc.remove(&item)
            } else {
                doc.remove(&format!("{item}/{method}"))
            }
        }
        ApiEdit::RenamePath { from, to } => {
            path_ok(to)?;
            doc.rename(&path_pointer(from), to)
        }
        ApiEdit::AddParameter { at, name, location } => {
            name_ok(name)?;
            if !LOCATIONS.contains(&location.as_str()) {
                return refuse("A parameter is in the query, a header, the path or a cookie.");
            }
            let node = target(doc, at)?;
            let taken = node.get("parameters").is_some_and(|l| {
                l.items().iter().any(|i| {
                    i.value.get("name").and_then(Node::as_str) == Some(name)
                        && i.value.get("in").and_then(Node::as_str) == Some(location)
                })
            });
            if taken {
                return refuse(format!(
                    "There is already a parameter {name} in the {location}."
                ));
            }
            let mut pairs = vec![
                ("in", Value::String(location.clone())),
                ("name", Value::String(name.clone())),
            ];
            if location == "path" {
                pairs.push(("required", Value::Bool(true)));
            }
            pairs.push(("schema", map([("type", Value::String("string".into()))])));
            doc.push(&format!("{at}/parameters"), &map(pairs))
        }
        ApiEdit::AddResponse { at, status } => {
            if !status_ok(status) {
                return refuse("A status is a code such as 200, a range such as 2XX, or default.");
            }
            let node = target(doc, at)?;
            if node.get("responses").and_then(|r| r.get(status)).is_some() {
                return refuse(format!("There is already a {status} response."));
            }
            doc.set(
                &format!("{at}/responses/{}", pointer_key(status)),
                &map([("description", Value::String(describe(status).into()))]),
            )
        }
        ApiEdit::AddBody { at, media } => {
            media_ok(media)?;
            let node = target(doc, at)?;
            if node.get("requestBody").is_some() {
                return refuse("The operation already has a request body.");
            }
            let content = Value::Object(Map::from_iter([(media.clone(), object_schema())]));
            doc.set(&format!("{at}/requestBody"), &map([("content", content)]))
        }
        ApiEdit::AddContent { at, media } => {
            media_ok(media)?;
            let node = target(doc, at)?;
            if node.get("content").and_then(|c| c.get(media)).is_some() {
                return refuse(format!("There is already a {media} body here."));
            }
            doc.set(
                &format!("{at}/content/{}", pointer_key(media)),
                &object_schema(),
            )
        }
        ApiEdit::Schema {
            pointer,
            reference,
            kind,
        } => {
            let node = walk(doc.root, pointer).and_then(|p| p.last().copied());
            if let Some(n) = node
                && n.is_map()
                && n.entries()
                    .iter()
                    .any(|e| !REPLACEABLE.contains(&e.key.as_str()))
            {
                return refuse(format!(
                    "This schema is changed in Text mode. {LOCK_REPLACE}"
                ));
            }
            // A description stays with the schema whatever it becomes.
            let description = node
                .and_then(|n| n.get("description"))
                .and_then(Node::as_str)
                .map(|d| ("description", Value::String(d.to_owned())));
            let value = match (reference, kind) {
                (Some(_), Some(_)) => {
                    return refuse("A schema here is a $ref or a type, not both.");
                }
                (Some(r), None) => {
                    ref_ok(r)?;
                    ("$ref", Value::String(r.clone()))
                }
                (None, Some(t)) => {
                    if !TYPES.contains(&t.as_str()) {
                        return refuse(format!("{t} is not a JSON Schema type."));
                    }
                    ("type", Value::String(t.clone()))
                }
                (None, None) => return doc.remove(pointer),
            };
            doc.set(pointer, &map(std::iter::once(value).chain(description)))
        }
    }
}

/// A linked doc of the feature, as the preview looks a file up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedDoc {
    pub a: u32,
    pub repo: String,
    pub path: String,
}

/// The endpoint preview of an api text and what the fold would derive from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub ops: Vec<Endpoint>,
    /// The rels the fold derives from this doc once the text is merged and read.
    pub rels: Vec<DerivedRel>,
    /// Files the text names that no linked doc is.
    pub unlinked: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Endpoint {
    /// `GET /orders/{id}`, as the summary keys it.
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub accepts: Vec<Named>,
    pub returns: Vec<Named>,
}

/// A file an operation accepts or returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    /// The repo path and pointer, as the summary holds it.
    #[serde(rename = "ref")]
    pub reference: String,
    pub path: String,
    /// The linked doc it is, when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<u32>,
}

/// The preview of the text of api doc `own`, in `repo` at `path`, among the
/// feature's linked `docs`. It reads the text with [`summarize`] and derives
/// with [`summary_rels`], exactly as ingest and the fold do.
pub fn preview(
    path: &str,
    text: &str,
    own: u32,
    repo: &str,
    docs: &[LinkedDoc],
) -> Result<Preview, ReadCode> {
    let summary = summarize(DocKind::Api, path, text.as_bytes())?;
    let mut linked: BTreeMap<(&str, &str), u32> = docs
        .iter()
        .map(|d| ((d.repo.as_str(), d.path.as_str()), d.a))
        .collect();
    linked.insert((repo, path), own);
    let (rels, unlinked) = summary_rels(own, repo, &summary, &linked);
    let summaries: BTreeMap<String, String> = form(path, text)
        .map(|f| {
            f.paths
                .into_iter()
                .flat_map(|p| p.ops)
                .filter_map(|o| Some((o.key, o.summary?)))
                .collect()
        })
        .unwrap_or_default();
    let named = |refs: &[String]| -> Vec<Named> {
        refs.iter()
            .map(|r| {
                let file = r.split('#').next().unwrap_or("").to_owned();
                Named {
                    doc: linked.get(&(repo, file.as_str())).copied(),
                    reference: r.clone(),
                    path: file,
                }
            })
            .collect()
    };
    let ops = summary
        .ops
        .iter()
        .map(|o| Endpoint {
            key: o.key.clone(),
            summary: summaries.get(&o.key).cloned(),
            accepts: named(&o.accepts),
            returns: named(&o.returns),
        })
        .collect();
    Ok(Preview {
        ops,
        rels: rels.into_iter().collect(),
        unlinked: unlinked.into_iter().take(MAX_UNLINKED).collect(),
    })
}

#[cfg(test)]
mod tests;
