//! The API form (docs/design/spec-editor.md#structured-forms), a port of `api-form.ts`: what the
//! editor shows of an OpenAPI file and the changes it asks for. As with the model form, the core
//! reads and changes the file through kbl-wasm and every change is a small replacement of the
//! text. The endpoint preview summarizes the unsaved text with the function ingest runs and
//! derives rels with the function the fold runs, so it shows what the feature's page shows once
//! the text is merged and read.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::doc_editor::Problem;
use super::feature_docs::{DocKind, DocRow, RelKind, kind_for, rel_text};
use super::model_form::{TextEdit, core_problems, read_edit, relative_path};
use super::plain::plain;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Schema {
    pub pointer: String,
    pub lock: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub type_lock: Option<String>,
    pub items_type: Option<String>,
    pub items_ref: Option<String>,
    /// An inline object's property names.
    pub fields: Vec<String>,
    /// Why the form will not swap this schema for a reference or a type.
    pub replace_lock: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Media {
    pub media: String,
    pub pointer: String,
    pub lock: Option<String>,
    pub schema: Option<Schema>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Param {
    pub pointer: String,
    pub lock: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "in")]
    pub place: Option<String>,
    pub required: bool,
    pub description: Option<String>,
    pub locked: BTreeMap<String, String>,
    pub schema: Option<Schema>,
    pub kept: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Body {
    pub pointer: String,
    pub lock: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub required: bool,
    pub description: Option<String>,
    pub locked: BTreeMap<String, String>,
    pub content: Vec<Media>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Response {
    pub status: String,
    pub pointer: String,
    pub lock: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub description: Option<String>,
    pub locked: BTreeMap<String, String>,
    pub content: Vec<Media>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Operation {
    pub method: String,
    pub key: String,
    pub pointer: String,
    pub lock: Option<String>,
    pub summary: Option<String>,
    #[serde(rename = "operationId")]
    pub operation_id: Option<String>,
    pub description: Option<String>,
    pub locked: BTreeMap<String, String>,
    pub params: Vec<Param>,
    pub body: Option<Body>,
    pub responses: Vec<Response>,
    pub kept: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PathForm {
    pub path: String,
    pub pointer: String,
    pub lock: Option<String>,
    pub params: Vec<Param>,
    pub ops: Vec<Operation>,
    pub kept: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub key: String,
    pub lines: Vec<String>,
    pub more: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApiForm {
    pub syntax: String,
    pub version: Option<String>,
    pub title: Option<String>,
    pub lock: Option<String>,
    pub paths: Vec<PathForm>,
    pub shown: Vec<Shown>,
    pub kept: Vec<String>,
    pub schemas: Vec<String>,
}

impl ApiForm {
    /// The line under the form's history: the title and the OpenAPI version.
    pub fn about(&self) -> String {
        let version = match &self.version {
            Some(v) => format!("OpenAPI {v}"),
            None => "no OpenAPI version".into(),
        };
        match &self.title {
            Some(t) if !t.is_empty() => format!("{t}, {version}"),
            _ => version,
        }
    }
}

/// One change, in the shape the core reads.
#[derive(Clone, Debug, PartialEq)]
pub enum ApiEdit {
    Set {
        pointer: String,
        value: Value,
    },
    Remove {
        pointer: String,
    },
    AddOperation {
        path: String,
        method: String,
    },
    RemoveOperation {
        path: String,
        method: String,
    },
    RenamePath {
        from: String,
        to: String,
    },
    AddParameter {
        at: String,
        name: String,
        place: String,
    },
    AddResponse {
        at: String,
        status: String,
    },
    AddBody {
        at: String,
        media: String,
    },
    AddContent {
        at: String,
        media: String,
    },
    /// Swaps a schema for a reference, a type, or nothing when both are None.
    Schema {
        pointer: String,
        reference: Option<String>,
        kind: Option<String>,
    },
}

impl ApiEdit {
    pub fn to_json(&self) -> String {
        match self {
            ApiEdit::Set { pointer, value } => {
                json!({"op": "set", "pointer": pointer, "value": value})
            }
            ApiEdit::Remove { pointer } => json!({"op": "remove", "pointer": pointer}),
            ApiEdit::AddOperation { path, method } => {
                json!({"op": "add_operation", "path": path, "method": method})
            }
            ApiEdit::RemoveOperation { path, method } => {
                json!({"op": "remove_operation", "path": path, "method": method})
            }
            ApiEdit::RenamePath { from, to } => {
                json!({"op": "rename_path", "from": from, "to": to})
            }
            ApiEdit::AddParameter { at, name, place } => {
                json!({"op": "add_parameter", "at": at, "name": name, "in": place})
            }
            ApiEdit::AddResponse { at, status } => {
                json!({"op": "add_response", "at": at, "status": status})
            }
            ApiEdit::AddBody { at, media } => json!({"op": "add_body", "at": at, "media": media}),
            ApiEdit::AddContent { at, media } => {
                json!({"op": "add_content", "at": at, "media": media})
            }
            ApiEdit::Schema {
                pointer,
                reference,
                kind,
            } => {
                let mut v = json!({"op": "schema", "pointer": pointer});
                if let Some(r) = reference {
                    v["ref"] = json!(r);
                }
                if let Some(k) = kind {
                    v["type"] = json!(k);
                }
                v
            }
        }
        .to_string()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Named {
    #[serde(rename = "ref")]
    pub reference: String,
    pub path: String,
    pub doc: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Endpoint {
    pub key: String,
    pub summary: Option<String>,
    pub accepts: Vec<Named>,
    pub returns: Vec<Named>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DerivedRel {
    pub from: u32,
    pub to: u32,
    pub rel: RelKind,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApiPreview {
    pub ops: Vec<Endpoint>,
    pub rels: Vec<DerivedRel>,
    pub unlinked: Vec<String>,
}

/// The methods an operation may have, in the order the core reads them.
pub const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];
/// Where a parameter may be.
pub const LOCATIONS: [&str; 4] = ["query", "header", "path", "cookie"];
pub const SCHEMA_TYPES: [&str; 7] = [
    "object", "string", "integer", "number", "boolean", "array", "null",
];

fn read_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "bad_syntax" => {
            "The text does not parse, so there is no form. Fix it in Text mode; the problems list says where."
        }
        "too_large" => "The text is too large for the form. Edit it in Text mode.",
        "too_deep" => "The file nests too deeply for the form. Edit it in Text mode.",
        "not_text" => "The text is not plain text, so there is no form.",
        "unsupported_version" => {
            "The preview reads OpenAPI 3.x. This file names another version, or none, so nothing is derived from it yet. Set openapi to 3.1.0."
        }
        "not_found" => "There is nothing to show yet.",
        _ => return None,
    })
}

fn plain_opt(s: &mut Option<String>) {
    if let Some(x) = s {
        *x = plain(x);
    }
}

fn plain_all(v: &mut [String]) {
    v.iter_mut().for_each(|s| *s = plain(s));
}

fn plain_map(m: &mut BTreeMap<String, String>) {
    m.values_mut().for_each(|s| *s = plain(s));
}

fn plain_schema(s: &mut Option<Schema>) {
    if let Some(s) = s {
        plain_opt(&mut s.reference);
        plain_opt(&mut s.items_ref);
        plain_all(&mut s.fields);
    }
}

fn plain_media(m: &mut [Media]) {
    for x in m {
        x.media = plain(&x.media);
        plain_schema(&mut x.schema);
    }
}

fn plain_params(ps: &mut [Param]) {
    for p in ps {
        plain_opt(&mut p.name);
        plain_opt(&mut p.description);
        plain_opt(&mut p.reference);
        plain_map(&mut p.locked);
        plain_schema(&mut p.schema);
        plain_all(&mut p.kept);
    }
}

/// Every string the page shows of a form, made plain.
fn plain_form(f: &mut ApiForm) {
    plain_opt(&mut f.title);
    plain_opt(&mut f.version);
    plain_all(&mut f.kept);
    plain_all(&mut f.schemas);
    for s in &mut f.shown {
        s.key = plain(&s.key);
        plain_all(&mut s.lines);
    }
    for p in &mut f.paths {
        p.path = plain(&p.path);
        plain_all(&mut p.kept);
        plain_params(&mut p.params);
        for o in &mut p.ops {
            o.key = plain(&o.key);
            plain_opt(&mut o.summary);
            plain_opt(&mut o.operation_id);
            plain_opt(&mut o.description);
            plain_map(&mut o.locked);
            plain_all(&mut o.kept);
            plain_params(&mut o.params);
            if let Some(b) = &mut o.body {
                plain_opt(&mut b.description);
                plain_opt(&mut b.reference);
                plain_map(&mut b.locked);
                plain_media(&mut b.content);
            }
            for r in &mut o.responses {
                r.status = plain(&r.status);
                plain_opt(&mut r.description);
                plain_opt(&mut r.reference);
                plain_map(&mut r.locked);
                plain_media(&mut r.content);
            }
        }
    }
}

/// The form for the text, or a sentence saying why there is none.
pub fn read_api_form(answer: &str, text: &str) -> Result<ApiForm, String> {
    if text.trim().is_empty() {
        return Err("The text is empty. Open a copy of the file, or type an OpenAPI file in Text mode, and the form follows it.".into());
    }
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    let fallback = "The form cannot read this text. Edit it in Text mode.";
    if let Some(f) = v.get("form") {
        let mut f: ApiForm = serde_json::from_value(f.clone()).map_err(|_| fallback)?;
        plain_form(&mut f);
        return Ok(f);
    }
    let code = v.get("error").and_then(Value::as_str).unwrap_or_default();
    Err(read_error(code).unwrap_or(fallback).into())
}

pub fn api_form(path: &str, text: &str) -> Result<ApiForm, String> {
    read_api_form(&kbl_wasm::api_form(path, text), text)
}

pub fn api_edit(path: &str, text: &str, e: &ApiEdit) -> Result<TextEdit, String> {
    read_edit(&kbl_wasm::api_edit(path, text, &e.to_json()))
}

/// The problems the core finds in an API file, with the files it offers to link.
pub fn api_problems(path: &str, text: &str, linked: &[String]) -> Vec<Problem> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let linked: Vec<Value> = linked.iter().map(|p| json!({ "path": p })).collect();
    core_problems(&kbl_wasm::api_problems(
        path,
        text,
        &Value::Array(linked).to_string(),
    ))
}

/// The endpoint preview of the unsaved text of `own`, among the feature's artifacts.
pub fn read_api_preview(answer: &str) -> Result<ApiPreview, String> {
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    if let Some(code) = v.get("error").and_then(Value::as_str) {
        return Err(read_error(code)
            .unwrap_or("The preview cannot read this text.")
            .into());
    }
    let mut p: ApiPreview =
        serde_json::from_value(v).map_err(|_| "The preview cannot read this text.")?;
    plain_all(&mut p.unlinked);
    for o in &mut p.ops {
        o.key = plain(&o.key);
        plain_opt(&mut o.summary);
        for n in o.accepts.iter_mut().chain(o.returns.iter_mut()) {
            n.reference = plain(&n.reference);
            n.path = plain(&n.path);
        }
    }
    Ok(p)
}

pub fn api_preview(own: &DocRow, text: &str, docs: &[DocRow]) -> Result<ApiPreview, String> {
    if text.trim().is_empty() {
        return Err("The text is empty, so there is nothing to preview.".into());
    }
    let body = json!({
        "own": own.a,
        "repo": own.repo,
        "docs": docs.iter().map(|d| json!({"a": d.a, "repo": d.repo, "path": d.path})).collect::<Vec<_>>(),
    });
    read_api_preview(&kbl_wasm::api_preview(&own.path, text, &body.to_string()))
}

/// One line for each rel the text derives, as the feature's page words it.
pub fn rel_lines(docs: &[DocRow], p: &ApiPreview) -> Vec<String> {
    p.rels
        .iter()
        .map(|r| rel_text(docs, r.from, r.to, r.rel))
        .collect()
}

/// The method and path of an endpoint key, `GET /orders`.
pub fn split_key(key: &str) -> (&str, &str) {
    key.split_once(' ').unwrap_or((key, ""))
}

fn escape(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

/// What a schema can be: a type written inline, a schema of this file, or a linked model,
/// written relative to `own`. Each is (value, label).
pub fn schema_choices(own: &DocRow, form: &ApiForm, docs: &[DocRow]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = SCHEMA_TYPES
        .iter()
        .map(|t| (format!("type:{t}"), format!("{t}, written here")))
        .collect();
    out.extend(form.schemas.iter().map(|n| {
        (
            format!("ref:#/components/schemas/{}", escape(n)),
            format!("{n}, in this file"),
        )
    }));
    let mut files: Vec<String> = docs
        .iter()
        .filter(|d| d.kind == DocKind::Model && d.repo == own.repo && d.path != own.path)
        .map(|d| relative_path(&own.path, &d.path))
        .collect();
    files.sort();
    out.extend(
        files
            .into_iter()
            .map(|p| (format!("ref:{p}"), format!("{p}, a linked model"))),
    );
    out
}

/// The value a schema's control holds: its reference, or its type, or "" for none.
pub fn schema_value(s: Option<&Schema>) -> String {
    let Some(s) = s else {
        return String::new();
    };
    if let Some(r) = &s.reference {
        return format!("ref:{r}");
    }
    match (&s.kind, &s.type_lock) {
        (Some(t), None) => format!("type:{t}"),
        _ => String::new(),
    }
}

/// The change for a schema's control. A new type of a schema written here sets only its type,
/// so its format and the rest stay; a reference, or a type in place of a reference, swaps the
/// schema. None when nothing changes.
pub fn schema_edit(s: Option<&Schema>, pointer: &str, value: &str) -> Option<ApiEdit> {
    if value == schema_value(s) {
        return None;
    }
    let pointer = pointer.to_string();
    if value.is_empty() {
        return Some(ApiEdit::Schema {
            pointer,
            reference: None,
            kind: None,
        });
    }
    if let Some(r) = value.strip_prefix("ref:") {
        return Some(ApiEdit::Schema {
            pointer,
            reference: Some(r.into()),
            kind: None,
        });
    }
    let t = value.strip_prefix("type:").unwrap_or(value).to_string();
    Some(match s {
        Some(s) if s.reference.is_none() => ApiEdit::Set {
            pointer: format!("{pointer}/type"),
            value: Value::String(t),
        },
        _ => ApiEdit::Schema {
            pointer,
            reference: None,
            kind: Some(t),
        },
    })
}

/// The words for a schema in the preview and beside its control.
pub fn schema_words(s: Option<&Schema>) -> String {
    let Some(s) = s else {
        return "no schema".into();
    };
    if let Some(r) = &s.reference {
        return r.clone();
    }
    if s.kind.as_deref() == Some("array") {
        return match (&s.items_ref, &s.items_type) {
            (Some(r), _) => format!("list of {r}"),
            (None, Some(t)) => format!("list of {t}"),
            _ => "list".into(),
        };
    }
    if !s.fields.is_empty() {
        return format!(
            "{} with {}",
            s.kind.as_deref().unwrap_or("object"),
            s.fields.join(", ")
        );
    }
    s.kind.clone().unwrap_or_else(|| "any value".into())
}

/// The change for a text keyword (summary, operationId, description, name): set, or taken out
/// when the box is emptied. None when nothing changes.
pub fn text_edit(pointer: &str, now: Option<&str>, value: &str, trim: bool) -> Option<ApiEdit> {
    let v = if trim { value.trim() } else { value };
    if now.unwrap_or_default() == v {
        return None;
    }
    let pointer = pointer.to_string();
    Some(if v.is_empty() {
        ApiEdit::Remove { pointer }
    } else {
        ApiEdit::Set {
            pointer,
            value: Value::String(v.into()),
        }
    })
}

/// The change for a required box: `required: true`, or the key taken out.
pub fn required_edit(pointer: &str, on: bool) -> ApiEdit {
    let pointer = format!("{pointer}/required");
    if on {
        ApiEdit::Set {
            pointer,
            value: Value::Bool(true),
        }
    } else {
        ApiEdit::Remove { pointer }
    }
}

/// Why a path cannot be used, or "" when it can. The core checks again.
pub fn api_path_problem(path: &str, taken: &[String]) -> String {
    if !path.starts_with('/') {
        "A path starts with /, as in /orders/{id}.".into()
    } else if path.chars().any(char::is_whitespace) {
        "A path has no spaces.".into()
    } else if taken.iter().any(|t| t == path) {
        format!("There is already a path {path}.")
    } else {
        String::new()
    }
}

/// Why a status cannot be used, or "" when it can: a code from 100 to 599, a range such as
/// 2XX, or default.
pub fn status_problem(status: &str, taken: &[String]) -> String {
    let b = status.as_bytes();
    let ok = status == "default"
        || (b.len() == 3
            && (b'1'..=b'5').contains(&b[0])
            && ((b[1].is_ascii_digit() && b[2].is_ascii_digit()) || &b[1..] == b"XX"));
    if !ok {
        "A status is a code such as 200, a range such as 2XX, or default.".into()
    } else if taken.iter().any(|t| t == status) {
        format!("There is already a {status} response.")
    } else {
        String::new()
    }
}

/// Why a media type cannot be used, or "" when it can.
pub fn media_problem(media: &str, taken: &[String]) -> String {
    let ok = match media.split_once('/') {
        Some((a, b)) => {
            let fine =
                |s: &str| !s.is_empty() && !s.contains('/') && !s.chars().any(char::is_whitespace);
            fine(a) && fine(b)
        }
        None => false,
    };
    if !ok {
        "A media type is written like application/json.".into()
    } else if taken.iter().any(|t| t == media) {
        format!("There is already a {media} body here.")
    } else {
        String::new()
    }
}

/// Why a parameter name cannot be used where it goes, or "" when it can.
pub fn param_problem(name: &str, place: &str, params: &[Param]) -> String {
    if name.trim().is_empty() {
        "Give the parameter a name.".into()
    } else if name != name.trim() {
        "A name cannot start or end with a space.".into()
    } else if params
        .iter()
        .any(|p| p.name.as_deref() == Some(name) && p.place.as_deref() == Some(place))
    {
        format!("There is already a parameter {name} in the {place}.")
    } else {
        String::new()
    }
}

/// The kind an unlinked file most likely is when the editor links it: what its path says,
/// else a model, since a `$ref` here names a schema.
pub fn link_kind(path: &str) -> DocKind {
    match kind_for(path) {
        k @ (DocKind::Api | DocKind::Model) => k,
        _ => DocKind::Model,
    }
}

/// The pointer the core gives a new path, operation or body, so the form can put the
/// keyboard on it.
pub fn path_pointer(path: &str) -> String {
    format!("/paths/{}", escape(path))
}

pub fn media_pointer(at: &str, media: &str) -> String {
    format!("{at}/content/{}", escape(media))
}

#[cfg(test)]
mod tests {
    use super::*;

    const API: &str = "openapi: 3.1.0
info:
  title: Views
  version: '1'
paths:
  /views:
    get:
      summary: List views
      responses:
        '200':
          description: The views.
          content:
            application/json:
              schema:
                $ref: '../models/view.schema.json'
    post:
      requestBody:
        content:
          application/json:
            schema:
              $ref: '../models/view.schema.json'
      responses:
        '201':
          description: Saved.
";

    fn apply(text: &str, e: &TextEdit) -> String {
        let mut u: Vec<u16> = text.encode_utf16().collect();
        u.splice(e.start..e.end, e.text.encode_utf16());
        String::from_utf16(&u).expect("text")
    }

    fn row(a: u32, kind: DocKind, path: &str) -> DocRow {
        DocRow {
            a,
            kind,
            repo: "GetFelix/KBL".into(),
            path: path.into(),
            title: path.into(),
            read: None,
            error: None,
            failing: false,
            save: None,
            pr: None,
        }
    }

    #[test]
    fn the_form_reads_paths_and_operations() {
        let f = api_form("api/views.yaml", API).expect("form");
        assert_eq!(f.about(), "Views, OpenAPI 3.1.0");
        assert_eq!(f.paths[0].path, "/views");
        let get = &f.paths[0].ops[0];
        assert_eq!(get.key, "GET /views");
        let r = &get.responses[0];
        assert_eq!(r.status, "200");
        assert_eq!(
            schema_words(r.content[0].schema.as_ref()),
            "../models/view.schema.json"
        );
        assert_eq!(split_key(&get.key), ("GET", "/views"));
        assert!(api_form("a.yaml", " ").is_err());
    }

    #[test]
    fn edits_are_text_replacements() {
        let path = "api/views.yaml";
        let e = ApiEdit::AddOperation {
            path: "/views/{id}".into(),
            method: "get".into(),
        };
        let next = apply(API, &api_edit(path, API, &e).expect("edit"));
        let f = api_form(path, &next).expect("form");
        assert_eq!(f.paths.len(), 2);
        let get = &f.paths[0].ops[0];
        let e = text_edit(
            &format!("{}/summary", get.pointer),
            get.summary.as_deref(),
            " ",
            true,
        );
        assert!(matches!(e, Some(ApiEdit::Remove { .. })));
        assert_eq!(status_problem("2XX", &[]), "",);
        assert!(!status_problem("600", &[]).is_empty());
        assert_eq!(media_problem("application/json", &[]), "");
        assert!(!media_problem("json", &[]).is_empty());
        assert_eq!(api_path_problem("/a b", &[]), "A path has no spaces.");
        assert_eq!(link_kind("docs/x.md"), DocKind::Model);
        assert_eq!(
            ApiEdit::Schema {
                pointer: "/p".into(),
                reference: None,
                kind: Some("string".into())
            }
            .to_json(),
            r#"{"op":"schema","pointer":"/p","type":"string"}"#
        );
    }

    #[test]
    fn the_preview_derives_rels_and_unlinked_files() {
        let own = row(2, DocKind::Api, "api/views.yaml");
        let model = row(3, DocKind::Model, "models/view.schema.json");
        let docs = vec![own.clone(), model.clone()];
        let p = api_preview(&own, API, &docs).expect("preview");
        assert_eq!(p.ops.len(), 2);
        assert_eq!(p.ops[0].returns[0].doc, Some(3));
        assert!(!rel_lines(&docs, &p).is_empty());
        let alone = api_preview(&own, API, std::slice::from_ref(&own)).expect("preview");
        assert_eq!(alone.unlinked, ["models/view.schema.json"]);
        let probs = api_problems("api/views.yaml", API, &[]);
        assert!(
            probs
                .iter()
                .any(|x| x.link.as_deref() == Some("models/view.schema.json")),
            "{probs:?}"
        );
        let choices = schema_choices(&own, &api_form("api/views.yaml", API).unwrap(), &docs);
        assert!(
            choices
                .iter()
                .any(|(v, _)| v == "ref:../models/view.schema.json")
        );
    }

    #[test]
    fn the_fixture_text_reads_and_names_its_unlinked_model() {
        const PAGES: &str = include_str!("../../fixtures/docs.json");
        let all: serde_json::Value = serde_json::from_str(PAGES).expect("fixture");
        let text = all["f-views"]["texts"]["api/views.yaml"]
            .as_str()
            .expect("text");
        let f = api_form("api/views.yaml", text).expect("form");
        assert_eq!(f.paths.len(), 2);
        assert_eq!(f.paths[1].params.len(), 1);
        let own = row(2, DocKind::Api, "api/views.yaml");
        let model = row(3, DocKind::Model, "models/view.schema.json");
        let p = api_preview(&own, text, &[own.clone(), model]).expect("preview");
        assert_eq!(p.ops.len(), 4);
        assert_eq!(p.unlinked, vec!["models/share.schema.json".to_string()]);
        let probs = api_problems("api/views.yaml", text, &["models/view.schema.json".into()]);
        assert!(
            probs
                .iter()
                .any(|p| p.link.as_deref() == Some("models/share.schema.json")),
            "{probs:?}"
        );
    }
}
