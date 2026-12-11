//! A bounded check of the JSON Schema 2020-12 keywords the model form edits.
//! It is not a meta-schema engine: a file it passes can still fail a stricter
//! tool, which is why the page says "checked for the fields this editor edits".

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::spans::{Kind, Node, pointer_key, walk};

/// Most problems reported for one file.
pub const MAX_PROBLEMS: usize = 50;
/// Most schema nodes the check visits.
const MAX_VISITS: usize = 20_000;

pub const TYPES: [&str; 7] = [
    "string", "number", "integer", "boolean", "object", "array", "null",
];

/// A linked doc a `$ref` may point to: its repo path and the definition names
/// its last read listed (empty when unknown).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linked {
    pub path: String,
    #[serde(default)]
    pub defs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// The JSON pointer of what is wrong.
    pub pointer: String,
    /// Where in the text, in bytes.
    #[serde(skip)]
    pub at: usize,
    pub message: String,
    /// The repo path of a file the text refers to that is not linked to the feature, so the page can offer to link it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

pub(crate) struct Check<'a> {
    pub root: &'a Node,
    pub path: &'a str,
    pub linked: &'a [Linked],
    pub out: Vec<Problem>,
    visits: usize,
}

impl<'a> Check<'a> {
    pub(crate) fn new(root: &'a Node, path: &'a str, linked: &'a [Linked]) -> Self {
        Check {
            root,
            path,
            linked,
            out: Vec::new(),
            visits: 0,
        }
    }

    pub(crate) fn say(&mut self, pointer: &str, node: &Node, message: impl Into<String>) {
        self.say_link(pointer, node, message, None);
    }

    fn say_link(
        &mut self,
        pointer: &str,
        node: &Node,
        message: impl Into<String>,
        link: Option<String>,
    ) {
        if self.out.len() < MAX_PROBLEMS {
            self.out.push(Problem {
                pointer: pointer.to_owned(),
                at: node.start,
                message: message.into(),
                link,
            });
        }
    }

    /// Whether the check has said all it may, or walked as far as it may.
    pub(crate) fn full(&self) -> bool {
        self.visits > MAX_VISITS || self.out.len() >= MAX_PROBLEMS
    }

    pub(crate) fn run(&mut self) {
        let root = self.root;
        if !root.is_map() && !matches!(root.as_str(), Some("true" | "false")) {
            return self.say("", root, "A schema is a map of keywords, or true or false.");
        }
        if let Some(s) = root.get("$schema")
            && !s.as_str().is_some_and(|s| s.contains("2020-12"))
        {
            self.say("/$schema", s, "The forms edit JSON Schema 2020-12. Set $schema to https://json-schema.org/draft/2020-12/schema.");
        }
        self.schema("", root);
    }

    pub(crate) fn schema(&mut self, at: &str, node: &Node) {
        self.visits += 1;
        if self.full() {
            return;
        }
        match &node.kind {
            Kind::Map { .. } => {}
            Kind::Scalar {
                text,
                quoted: false,
            } if text == "true" || text == "false" => return,
            Kind::Alias => return,
            _ => return self.say(at, node, "A schema is a map of keywords, or true or false."),
        }
        for e in node.entries() {
            let p = format!("{at}/{}", pointer_key(&e.key));
            let v = &e.value;
            match e.key.as_str() {
                "type" => self.kind_of(&p, v),
                "title" | "description" | "format" | "$comment" => {
                    if !matches!(v.kind, Kind::Scalar { .. } | Kind::Alias) {
                        self.say(&p, v, format!("{} is text.", e.key));
                    }
                }
                "properties" | "$defs" | "definitions" | "patternProperties" => {
                    if !v.is_map() {
                        self.say(&p, v, format!("{} is a map from names to schemas.", e.key));
                        continue;
                    }
                    for c in v.entries() {
                        self.schema(&format!("{p}/{}", pointer_key(&c.key)), &c.value);
                    }
                }
                "items" | "additionalProperties" | "not" | "contains" => self.schema(&p, v),
                "required" => self.required(&p, v, node.get("properties")),
                "enum" => self.enumeration(&p, v),
                "oneOf" | "anyOf" | "allOf" => {
                    let items = v.items();
                    if !matches!(v.kind, Kind::List { .. }) || items.is_empty() {
                        self.say(
                            &p,
                            v,
                            format!("{} is a list of at least one schema.", e.key),
                        );
                        continue;
                    }
                    for (i, it) in items.iter().enumerate() {
                        self.schema(&format!("{p}/{i}"), &it.value);
                    }
                }
                "$ref" => self.reference(&p, v),
                _ => {}
            }
        }
    }

    fn kind_of(&mut self, p: &str, v: &Node) {
        let names: Vec<Option<&str>> = match &v.kind {
            Kind::Scalar { .. } => vec![v.as_str()],
            Kind::List { items, .. } if !items.is_empty() => items.iter().map(|i| i.value.as_str()).collect(),
            Kind::Alias => return,
            _ => return self.say(p, v, "type is one of string, number, integer, boolean, object, array or null, or a list of them."),
        };
        let mut seen = BTreeSet::new();
        for n in names {
            match n {
                Some(t) if TYPES.contains(&t) => {
                    if !seen.insert(t) {
                        self.say(p, v, format!("type lists {t} twice."));
                    }
                }
                Some(t) => self.say(p, v, format!("{t} is not a JSON Schema type. Use string, number, integer, boolean, object, array or null.")),
                None => self.say(p, v, "Each type is a name such as string."),
            }
        }
    }

    fn required(&mut self, p: &str, v: &Node, props: Option<&Node>) {
        let Kind::List { items, .. } = &v.kind else {
            return self.say(p, v, "required is a list of property names.");
        };
        let mut seen = BTreeSet::new();
        for (i, it) in items.iter().enumerate() {
            let at = format!("{p}/{i}");
            match it.value.as_str() {
                Some(name) => {
                    if !seen.insert(name.to_owned()) {
                        self.say(&at, &it.value, format!("required names {name} twice."));
                    } else if let Some(props) = props
                        && props.is_map()
                        && props.get(name).is_none()
                    {
                        self.say(
                            &at,
                            &it.value,
                            format!("required names {name}, which is not a property here."),
                        );
                    }
                }
                None => self.say(&at, &it.value, "Each required entry is a property name."),
            }
        }
    }

    fn enumeration(&mut self, p: &str, v: &Node) {
        let Kind::List { items, .. } = &v.kind else {
            return self.say(p, v, "enum is a list of the allowed values.");
        };
        if items.is_empty() {
            return self.say(p, v, "enum lists no value, so nothing would be valid.");
        }
        let mut seen = BTreeSet::new();
        for (i, it) in items.iter().enumerate() {
            if let Some(s) = it.value.as_str()
                && !seen.insert(s.to_owned())
            {
                self.say(
                    &format!("{p}/{i}"),
                    &it.value,
                    format!("enum lists {s} twice."),
                );
            }
        }
    }

    pub(crate) fn reference(&mut self, p: &str, v: &Node) {
        let Some(r) = v.as_str() else {
            return self.say(
                p,
                v,
                "$ref is a reference such as #/$defs/Name or a file path.",
            );
        };
        let (file, fragment) = r.split_once('#').unwrap_or((r, ""));
        if file.is_empty() {
            if !fragment.is_empty() && walk(self.root, fragment).is_none() {
                self.say(p, v, format!("$ref {r} names nothing in this file."));
            }
            return;
        }
        let first = file.split('/').next().unwrap_or("");
        if first.contains(':') || file.starts_with('/') {
            return self.say(
                p,
                v,
                format!("$ref {r} points outside the repo. KBL never follows it."),
            );
        }
        let target = resolve(self.path, file);
        match target
            .as_deref()
            .and_then(|t| self.linked.iter().find(|l| l.path == t))
        {
            None => self.say_link(
                p,
                v,
                format!("$ref {file} is not a linked artifact of this feature."),
                target,
            ),
            Some(l) => {
                let def = fragment
                    .strip_prefix("/$defs/")
                    .or_else(|| fragment.strip_prefix("/definitions/"));
                if let Some(d) = def
                    && !d.contains('/')
                    && !l.defs.is_empty()
                    && !l.defs.iter().any(|x| x == d)
                {
                    self.say(p, v, format!("{file} defines no {d}, as it was last read."));
                }
            }
        }
    }
}

/// A repo path for `reference`, relative to the directory of `own`. None when it leaves the repo.
pub fn resolve(own: &str, reference: &str) -> Option<String> {
    let mut parts: Vec<&str> = own.split('/').collect();
    parts.pop();
    for seg in reference.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The shortest reference from the file `own` to the repo path `to`.
pub fn relative(own: &str, to: &str) -> String {
    let from: Vec<&str> = own.split('/').collect();
    let from = &from[..from.len().saturating_sub(1)];
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from
        .iter()
        .zip(&to_parts)
        .take_while(|(a, b)| a == b)
        .count()
        .min(to_parts.len().saturating_sub(1));
    let mut out: Vec<&str> = vec![".."; from.len() - common];
    out.extend(&to_parts[common..]);
    out.join("/")
}
