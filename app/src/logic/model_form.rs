//! The model form (docs/design/spec-editor.md#forms-for-models), a port of `model-form.ts`:
//! what the editor shows of a JSON Schema model and the changes it asks for. The schema is read
//! and changed by the core through kbl-wasm, so the form and the text cannot disagree: every
//! change is a small replacement of the text, applied to the one text box, so undo covers form
//! and text alike.

use serde::Deserialize;
use serde_json::{Value, json};

use super::doc_editor::Problem;
use super::feature_docs::{DocKind, DocRow};
use super::plain::plain;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Field {
    pub name: String,
    pub pointer: String,
    /// Why the form leaves this field to Text mode, when it does.
    pub lock: Option<String>,
    pub required: bool,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub type_lock: Option<String>,
    pub description: Option<String>,
    pub format: Option<String>,
    #[serde(rename = "enum")]
    pub choices: Option<Vec<String>>,
    pub enum_lock: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub items_type: Option<String>,
    pub items_ref: Option<String>,
    /// Keywords the form does not edit, which stay in the text as written.
    pub kept: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Member {
    pub pointer: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Combo {
    pub keyword: String,
    pub pointer: String,
    pub members: Vec<Member>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SchemaForm {
    pub name: String,
    pub pointer: String,
    pub lock: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub fields: Vec<Field>,
    pub combos: Vec<Combo>,
    pub kept: Vec<String>,
}

impl SchemaForm {
    /// The heading a schema shows under.
    pub fn heading(&self) -> String {
        if self.pointer.is_empty() {
            "The whole file".into()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Form {
    pub syntax: String,
    pub defs_table: String,
    pub schemas: Vec<SchemaForm>,
}

/// One change, in the shape the core reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Set {
        pointer: String,
        value: Value,
    },
    Remove {
        pointer: String,
    },
    AddField {
        schema: String,
        name: String,
        kind: String,
    },
    RemoveField {
        schema: String,
        name: String,
    },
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
        kind: String,
    },
}

impl Edit {
    pub fn to_json(&self) -> String {
        match self {
            Edit::Set { pointer, value } => {
                json!({"op": "set", "pointer": pointer, "value": value})
            }
            Edit::Remove { pointer } => json!({"op": "remove", "pointer": pointer}),
            Edit::AddField { schema, name, kind } => {
                json!({"op": "add_field", "schema": schema, "name": name, "type": kind})
            }
            Edit::RemoveField { schema, name } => {
                json!({"op": "remove_field", "schema": schema, "name": name})
            }
            Edit::RenameField { schema, from, to } => {
                json!({"op": "rename_field", "schema": schema, "from": from, "to": to})
            }
            Edit::Required { schema, name, on } => {
                json!({"op": "required", "schema": schema, "name": name, "on": on})
            }
            Edit::AddDef { name, kind } => json!({"op": "add_def", "name": name, "type": kind}),
        }
        .to_string()
    }
}

/// A replacement of the text, in UTF-16 code units as a text box counts them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GraphNode {
    pub label: String,
    pub external: bool,
    pub col: u32,
    pub row: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RefGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<(usize, usize)>,
    pub columns: u32,
    pub rows: u32,
    pub omitted: usize,
}

/// The types a field can have, in the order the menu lists them.
pub const TYPES: [&str; 7] = [
    "string", "integer", "number", "boolean", "object", "array", "null",
];

fn read_error(code: &str) -> &'static str {
    match code {
        "bad_syntax" => {
            "The text does not parse, so there is no form. Fix it in Text mode; the problems list says where."
        }
        "too_large" => "The text is too large for the form. Edit it in Text mode.",
        "too_deep" => "The schema nests too deeply for the form. Edit it in Text mode.",
        "not_text" => "The text is not plain text, so there is no form.",
        "unsupported_version" => {
            "The form reads JSON Schema 2020-12. This file names another version, so edit it in Text mode."
        }
        "not_found" => "There is nothing to show yet.",
        _ => "The form cannot read this text. Edit it in Text mode.",
    }
}

/// Every string the page shows of a form, made plain.
fn plain_form(f: &mut Form) {
    let p = |s: &mut String| *s = plain(s);
    let po = |s: &mut Option<String>| {
        if let Some(x) = s {
            *x = plain(x);
        }
    };
    for s in &mut f.schemas {
        p(&mut s.name);
        po(&mut s.title);
        po(&mut s.description);
        s.kept.iter_mut().for_each(p);
        for c in &mut s.combos {
            c.members.iter_mut().for_each(|m| p(&mut m.label));
        }
        for x in &mut s.fields {
            p(&mut x.name);
            po(&mut x.description);
            po(&mut x.format);
            po(&mut x.reference);
            po(&mut x.items_ref);
            if let Some(c) = &mut x.choices {
                c.iter_mut().for_each(p);
            }
            x.kept.iter_mut().for_each(p);
        }
    }
}

/// The form for the text, or a sentence saying why there is none. An empty text has none.
pub fn read_form(answer: &str, text: &str) -> Result<Form, String> {
    if text.trim().is_empty() {
        return Err("The text is empty. Open a copy of the file, or type a schema in Text mode, and the form follows it.".into());
    }
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    if let Some(f) = v.get("form") {
        let mut f: Form = serde_json::from_value(f.clone()).map_err(|_| read_error(""))?;
        plain_form(&mut f);
        return Ok(f);
    }
    Err(read_error(v.get("error").and_then(Value::as_str).unwrap_or_default()).into())
}

pub fn model_form(path: &str, text: &str) -> Result<Form, String> {
    read_form(&kbl_wasm::model_form(path, text), text)
}

/// The change as text, or the sentence that says why the form refused it.
pub fn read_edit(answer: &str) -> Result<TextEdit, String> {
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(plain(e));
    }
    match (
        v.get("start").and_then(Value::as_u64),
        v.get("end").and_then(Value::as_u64),
        v.get("text").and_then(Value::as_str),
    ) {
        (Some(s), Some(e), Some(t)) => Ok(TextEdit {
            start: s as usize,
            end: e as usize,
            text: t.into(),
        }),
        _ => Err("The form could not make that change. Make it in Text mode.".into()),
    }
}

pub fn model_edit(path: &str, text: &str, e: &Edit) -> Result<TextEdit, String> {
    read_edit(&kbl_wasm::model_edit(path, text, &e.to_json()))
}

/// The shortest reference from the file `own` to the repo path `to`, as the core writes it.
pub fn relative_path(own: &str, to: &str) -> String {
    let from: Vec<&str> = own.split('/').collect();
    let from = &from[..from.len().saturating_sub(1)];
    let parts: Vec<&str> = to.split('/').collect();
    let mut same = 0;
    while same < from.len() && same + 1 < parts.len() && from[same] == parts[same] {
        same += 1;
    }
    let mut out: Vec<&str> = vec![".."; from.len() - same];
    out.extend(&parts[same..]);
    out.join("/")
}

/// The repo paths of the feature's other artifacts in the same repo: what a `$ref` to another
/// file may name.
pub fn linked_paths(own: &DocRow, docs: &[DocRow]) -> Vec<String> {
    let mut v: Vec<String> = docs
        .iter()
        .filter(|d| d.repo == own.repo && d.path != own.path)
        .map(|d| d.path.clone())
        .collect();
    v.sort();
    v
}

/// What a `$ref` can point at: the file's own definitions, then the linked model files,
/// written relative to `own`. Each is (value, label).
pub fn ref_choices(own: &DocRow, form: &Form, docs: &[DocRow]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = form
        .schemas
        .iter()
        .filter(|s| !s.pointer.is_empty())
        .map(|s| {
            (
                format!("#{}", s.pointer),
                format!("{}, in this file", s.name),
            )
        })
        .collect();
    let mut files: Vec<String> = docs
        .iter()
        .filter(|d| d.kind == DocKind::Model && d.repo == own.repo && d.path != own.path)
        .map(|d| relative_path(&own.path, &d.path))
        .collect();
    files.sort();
    out.extend(files.into_iter().map(|p| {
        let label = format!("{p}, a linked model");
        (p, label)
    }));
    out
}

/// The core's problems answer as the editor's list: a line, the words, and the repo path of a
/// file the text names that is not linked.
pub fn core_problems(answer: &str) -> Vec<Problem> {
    let all: Vec<Value> = serde_json::from_str(answer).unwrap_or_default();
    all.iter()
        .map(|p| Problem {
            line: p.get("line").and_then(Value::as_u64).unwrap_or(0) as usize,
            message: plain(p.get("message").and_then(Value::as_str).unwrap_or_default()),
            link: p.get("link").and_then(Value::as_str).map(plain),
        })
        .collect()
}

/// The problems the core finds in a model. `linked` holds repo paths.
pub fn model_problems(path: &str, text: &str, linked: &[String]) -> Vec<Problem> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let linked: Vec<Value> = linked.iter().map(|p| json!({ "path": p })).collect();
    core_problems(&kbl_wasm::model_problems(
        path,
        text,
        &Value::Array(linked).to_string(),
    ))
}

/// The text box's problems and the core's, as one list. A file that is not JSON already says so
/// once.
pub fn merge_problems(base: Vec<Problem>, core: Vec<Problem>, max: usize) -> Vec<Problem> {
    let broken = base
        .iter()
        .any(|p| p.message.starts_with("This is not valid JSON"));
    let mut out = base;
    if !broken {
        out.extend(core);
    }
    out.truncate(max);
    out
}

/// The reference graph, or None when the text has none to draw.
pub fn read_graph(answer: &str) -> Option<RefGraph> {
    let v: Value = serde_json::from_str(answer).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    let mut g: RefGraph = serde_json::from_value(v).ok()?;
    g.nodes.iter_mut().for_each(|n| n.label = plain(&n.label));
    g.edges
        .retain(|&(a, b)| a < g.nodes.len() && b < g.nodes.len());
    Some(g)
}

pub fn model_graph(path: &str, text: &str) -> Option<RefGraph> {
    if text.trim().is_empty() {
        return None;
    }
    read_graph(&kbl_wasm::model_graph(path, text))
}

/// One line per reference, the same facts as the drawing.
pub fn graph_lines(g: &RefGraph) -> Vec<String> {
    g.edges
        .iter()
        .map(|&(a, b)| {
            format!(
                "{} refers to {}{}",
                g.nodes[a].label,
                g.nodes[b].label,
                if g.nodes[b].external {
                    ", in another file"
                } else {
                    ""
                }
            )
        })
        .collect()
}

/// The words for a field's type in the preview table.
pub fn type_words(f: &Field) -> String {
    if let Some(r) = &f.reference {
        return format!("see {r}");
    }
    if f.kind.as_deref() == Some("array") {
        return match (&f.items_ref, &f.items_type) {
            (Some(r), _) => format!("list of {r}"),
            (None, Some(t)) => format!("list of {t}"),
            _ => "list".into(),
        };
    }
    if let Some(c) = f.choices.as_ref().filter(|c| !c.is_empty()) {
        return format!("one of {}", c.join(", "));
    }
    match (&f.kind, &f.type_lock) {
        (Some(k), _) => k.clone(),
        (None, Some(_)) => "several types".into(),
        _ => "any".into(),
    }
}

/// The value an enum box holds.
pub fn enum_text(values: Option<&[String]>) -> String {
    values.unwrap_or_default().join(", ")
}

/// The list an enum box is read back as: comma separated, blanks dropped, no repeats.
pub fn enum_values(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|x| x == s) {
            out.push(s.into());
        }
    }
    out
}

/// Why a field name cannot be used, or "" when it can. The core checks again.
pub fn name_problem(name: &str, taken: &[String]) -> String {
    if name.trim().is_empty() {
        "Give the field a name.".into()
    } else if name != name.trim() {
        "A name cannot start or end with a space.".into()
    } else if taken.iter().any(|t| t == name) {
        format!("There is already a field named {name}.")
    } else {
        String::new()
    }
}

/// The keyword a field's control sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyword {
    Description,
    Format,
    Type,
    Ref,
}

impl Keyword {
    fn key(self) -> &'static str {
        match self {
            Keyword::Description => "description",
            Keyword::Format => "format",
            Keyword::Type => "type",
            Keyword::Ref => "$ref",
        }
    }
}

/// The change for a field's control: setting a keyword, or taking it out when the box is
/// emptied. None when nothing changes.
pub fn keyword_edit(f: &Field, keyword: Keyword, value: &str) -> Option<Edit> {
    let now = match keyword {
        Keyword::Ref => &f.reference,
        Keyword::Type => &f.kind,
        Keyword::Description => &f.description,
        Keyword::Format => &f.format,
    };
    let v = if keyword == Keyword::Description {
        value
    } else {
        value.trim()
    };
    if now.as_deref().unwrap_or_default() == v {
        return None;
    }
    let pointer = format!("{}/{}", f.pointer, keyword.key());
    Some(if v.is_empty() {
        Edit::Remove { pointer }
    } else {
        Edit::Set {
            pointer,
            value: Value::String(v.into()),
        }
    })
}

/// The change for a schema's description box.
pub fn schema_description_edit(s: &SchemaForm, value: &str) -> Option<Edit> {
    if s.description.as_deref().unwrap_or_default() == value {
        return None;
    }
    let pointer = format!("{}/description", s.pointer);
    Some(if value.is_empty() {
        Edit::Remove { pointer }
    } else {
        Edit::Set {
            pointer,
            value: Value::String(value.into()),
        }
    })
}

/// The change for the enum box.
pub fn enum_edit(f: &Field, text: &str) -> Option<Edit> {
    let next = enum_values(text);
    if next == f.choices.clone().unwrap_or_default() {
        return None;
    }
    let pointer = format!("{}/enum", f.pointer);
    Some(if next.is_empty() {
        Edit::Remove { pointer }
    } else {
        Edit::Set {
            pointer,
            value: json!(next),
        }
    })
}

/// The change for the items type of a list field.
pub fn items_edit(f: &Field, kind: &str) -> Option<Edit> {
    if f.items_type.as_deref().unwrap_or_default() == kind || f.items_ref.is_some() {
        return None;
    }
    Some(if kind.is_empty() {
        Edit::Remove {
            pointer: format!("{}/items", f.pointer),
        }
    } else {
        Edit::Set {
            pointer: format!("{}/items/type", f.pointer),
            value: Value::String(kind.into()),
        }
    })
}

/// The pointer of a new definition, so the form can put the keyboard on it.
pub fn def_pointer(form: &Form, name: &str) -> String {
    format!(
        "/{}/{}",
        form.defs_table,
        name.replace('~', "~0").replace('/', "~1")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "View",
  "type": "object",
  "required": ["name"],
  "properties": {
    "name": { "type": "string", "description": "What the view is called." },
    "filter": { "$ref": "#/$defs/Filter" }
  },
  "$defs": {
    "Filter": { "type": "object", "properties": { "tags": { "type": "array", "items": { "type": "string" } } } }
  }
}
"##;

    fn apply(text: &str, e: &TextEdit) -> String {
        let mut u: Vec<u16> = text.encode_utf16().collect();
        u.splice(e.start..e.end, e.text.encode_utf16());
        String::from_utf16(&u).expect("text")
    }

    #[test]
    fn the_form_reads_schemas_and_fields() {
        let f = model_form("models/view.schema.json", MODEL).expect("form");
        assert_eq!(f.schemas.len(), 2);
        assert_eq!(f.schemas[0].heading(), "The whole file");
        let name = &f.schemas[0].fields[0];
        assert!(name.required);
        assert_eq!(type_words(name), "string");
        assert_eq!(type_words(&f.schemas[0].fields[1]), "see #/$defs/Filter");
        assert_eq!(type_words(&f.schemas[1].fields[0]), "list of string");
        let g = model_graph("models/view.schema.json", MODEL).expect("graph");
        assert_eq!(graph_lines(&g), ["Root refers to Filter"]);
        assert!(model_form("m.json", "  ").is_err());
        assert!(
            model_form("m.json", "{")
                .unwrap_err()
                .starts_with("The text does not parse")
        );
    }

    #[test]
    fn edits_are_text_replacements() {
        let path = "models/view.schema.json";
        let f = model_form(path, MODEL).expect("form");
        let e = Edit::AddField {
            schema: String::new(),
            name: "owner".into(),
            kind: "string".into(),
        };
        let next = apply(MODEL, &model_edit(path, MODEL, &e).expect("edit"));
        let f2 = model_form(path, &next).expect("form");
        assert_eq!(f2.schemas[0].fields.len(), 3);
        let d = keyword_edit(&f.schemas[0].fields[0], Keyword::Description, "").expect("edit");
        assert_eq!(
            d,
            Edit::Remove {
                pointer: "/properties/name/description".into()
            }
        );
        assert_eq!(
            keyword_edit(&f.schemas[0].fields[0], Keyword::Type, " string "),
            None
        );
        assert_eq!(enum_values("a, b,, a "), ["a", "b"]);
        assert_eq!(
            name_problem("name", &["name".into()]),
            "There is already a field named name."
        );
        assert_eq!(
            relative_path("models/view.schema.json", "models/filter.json"),
            "filter.json"
        );
        assert_eq!(
            relative_path("models/a/v.json", "api/x.yaml"),
            "../../api/x.yaml"
        );
        assert_eq!(def_pointer(&f, "a/b"), "/$defs/a~1b");
    }

    #[test]
    fn problems_merge_once() {
        let base = vec![Problem {
            line: 1,
            message: "This is not valid JSON: x".into(),
            link: None,
        }];
        let core = vec![Problem {
            line: 2,
            message: "y".into(),
            link: None,
        }];
        assert_eq!(merge_problems(base, core.clone(), 10).len(), 1);
        assert_eq!(merge_problems(Vec::new(), core, 10).len(), 1);
        let p = model_problems(
            "models/view.schema.json",
            &MODEL.replace("#/$defs/Filter", "filter.json"),
            &[],
        );
        assert!(
            p.iter()
                .any(|x| x.link.as_deref() == Some("models/filter.json")),
            "{p:?}"
        );
    }
}
