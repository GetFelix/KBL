//! A bounded check of the OpenAPI 3.x parts the API form edits: the version,
//! paths and their templates, operations, parameters, request bodies,
//! responses and the schemas they carry. Schemas go through the model form's
//! JSON Schema check. It is not a validator of the whole specification: a file
//! it passes can still fail a stricter tool, which is why the page says
//! "checked for the fields this editor edits".

use std::collections::BTreeSet;

use super::{LOCATIONS, status_ok};
use crate::doc_read::METHODS;
use crate::model_form::check::Check;
use crate::model_form::spans::{Kind, Node, pointer_key, walk};

/// A parameter as declared, for the path template check.
struct Declared<'a> {
    name: String,
    location: String,
    pointer: String,
    node: &'a Node,
}

pub(super) fn run(c: &mut Check<'_>) {
    let root = c.root;
    if !root.is_map() {
        return c.say(
            "",
            root,
            "An OpenAPI file is a map with openapi, info and paths.",
        );
    }
    let v30 = match root.get("openapi") {
        None => {
            c.say(
                "",
                root,
                "The file names no OpenAPI version. Add openapi: 3.1.0 at the top.",
            );
            false
        }
        Some(v) => match v.as_str() {
            Some(s) if s.starts_with("3.") => s.starts_with("3.0"),
            _ => {
                c.say(
                    "/openapi",
                    v,
                    "The forms edit OpenAPI 3.x. Set openapi to 3.1.0 or 3.0.3.",
                );
                false
            }
        },
    };
    let Some(paths) = root.get("paths") else {
        return;
    };
    if !paths.is_map() {
        if !matches!(paths.kind, Kind::Alias) {
            c.say(
                "/paths",
                paths,
                "paths is a map from paths such as /orders to their operations.",
            );
        }
        return;
    }
    let mut ids = BTreeSet::new();
    for e in paths.entries() {
        if c.full() {
            return;
        }
        let p = format!("/paths/{}", pointer_key(&e.key));
        path_item(c, &p, &e.key, &e.value, v30, &mut ids);
    }
}

/// The names in a path's `{braces}`, or None when a brace is unmatched.
fn template(route: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = route;
    loop {
        match (rest.find('{'), rest.find('}')) {
            (None, None) => return Some(out),
            (Some(o), Some(e)) if o < e => {
                let name = &rest[o + 1..e];
                if name.is_empty() || name.contains('{') {
                    return None;
                }
                out.push(name.to_owned());
                rest = &rest[e + 1..];
            }
            _ => return None,
        }
    }
}

fn path_item<'a>(
    c: &mut Check<'a>,
    p: &str,
    route: &str,
    node: &'a Node,
    v30: bool,
    ids: &mut BTreeSet<String>,
) {
    if !route.starts_with('/') {
        c.say(
            p,
            node,
            format!("{route} does not start with /. Each path in paths starts with /."),
        );
    }
    let names = template(route);
    if names.is_none() {
        c.say(p, node, format!("{route} has a {{ or }} without its pair."));
    }
    match node.kind {
        Kind::Map { .. } => {}
        Kind::Alias => return,
        _ => {
            return c.say(
                p,
                node,
                "A path is a map of its operations, such as get and post.",
            );
        }
    }
    if let Some(r) = node.get("$ref") {
        return c.reference(&format!("{p}/$ref"), r);
    }
    let shared = match node.get("parameters") {
        Some(ps) => parameters(c, &format!("{p}/parameters"), ps),
        None => Some(Vec::new()),
    };
    if let (Some(names), Some(shared)) = (&names, &shared) {
        for d in shared.iter().filter(|d| d.location == "path") {
            if !names.contains(&d.name) {
                c.say(
                    &d.pointer,
                    d.node,
                    format!("The path parameter {} is not in the path {route}.", d.name),
                );
            }
        }
    }
    for m in METHODS {
        if let Some(op) = node.get(m) {
            let ctx = Op {
                route,
                method: m,
                names: names.as_deref(),
                shared: shared.as_deref(),
                v30,
            };
            operation(c, &format!("{p}/{m}"), op, &ctx, ids);
        }
    }
}

struct Op<'a, 'n> {
    route: &'a str,
    method: &'a str,
    names: Option<&'a [String]>,
    shared: Option<&'a [Declared<'n>]>,
    v30: bool,
}

fn text(c: &mut Check<'_>, p: &str, node: &Node, key: &str) {
    if !matches!(node.kind, Kind::Scalar { .. } | Kind::Alias) {
        c.say(p, node, format!("{key} is text."));
    }
}

fn operation<'a>(
    c: &mut Check<'a>,
    p: &str,
    op: &'a Node,
    ctx: &Op<'_, 'a>,
    ids: &mut BTreeSet<String>,
) {
    match op.kind {
        Kind::Map { .. } => {}
        Kind::Alias => return,
        _ => return c.say(p, op, "An operation is a map with its responses."),
    }
    for k in ["summary", "description"] {
        if let Some(v) = op.get(k) {
            text(c, &format!("{p}/{k}"), v, k);
        }
    }
    if let Some(v) = op.get("operationId") {
        let at = format!("{p}/operationId");
        match v.as_str() {
            Some(id) if !ids.insert(id.to_owned()) => c.say(
                &at,
                v,
                format!("operationId {id} is used by another operation too."),
            ),
            Some(_) => {}
            None => text(c, &at, v, "operationId"),
        }
    }
    let own = match op.get("parameters") {
        Some(ps) => parameters(c, &format!("{p}/parameters"), ps),
        None => Some(Vec::new()),
    };
    if let (Some(names), Some(shared), Some(own)) = (ctx.names, ctx.shared, &own) {
        let declared: BTreeSet<&str> = shared
            .iter()
            .chain(own)
            .filter(|d| d.location == "path")
            .map(|d| d.name.as_str())
            .collect();
        for n in names {
            if !declared.contains(n.as_str()) {
                c.say(
                    p,
                    op,
                    format!(
                        "{} {} has {{{n}}} in its path, but no path parameter named {n}.",
                        ctx.method.to_ascii_uppercase(),
                        ctx.route
                    ),
                );
            }
        }
        for d in own.iter().filter(|d| d.location == "path") {
            if !names.contains(&d.name) {
                c.say(
                    &d.pointer,
                    d.node,
                    format!(
                        "The path parameter {} is not in the path {}.",
                        d.name, ctx.route
                    ),
                );
            }
        }
    }
    if let Some(b) = op.get("requestBody") {
        body(c, &format!("{p}/requestBody"), b);
    }
    match op.get("responses") {
        None if ctx.v30 => c.say(p, op, "An operation lists at least one response."),
        None => {}
        Some(r) => responses(c, &format!("{p}/responses"), r),
    }
}

/// Checks a parameter list. Answers what it declares, or None when a
/// parameter could not be read (an alias, or a `$ref` outside this file), so
/// the path template is not checked against a list that is not known.
fn parameters<'a>(c: &mut Check<'a>, p: &str, list: &'a Node) -> Option<Vec<Declared<'a>>> {
    let items = match &list.kind {
        Kind::List { items, .. } => items,
        Kind::Alias => return None,
        _ => {
            c.say(p, list, "parameters is a list of parameters.");
            return None;
        }
    };
    let mut out = Vec::new();
    let mut known = true;
    let mut seen = BTreeSet::new();
    for (i, it) in items.iter().enumerate() {
        let ip = format!("{p}/{i}");
        let n = &it.value;
        match n.kind {
            Kind::Map { .. } => {}
            Kind::Alias => {
                known = false;
                continue;
            }
            _ => {
                c.say(&ip, n, "Each parameter is a map with a name and an in.");
                continue;
            }
        }
        // A parameter defined elsewhere in the file is read there for its name and place.
        let (def, own) = match n.get("$ref") {
            Some(r) => {
                c.reference(&format!("{ip}/$ref"), r);
                let inside = r
                    .as_str()
                    .and_then(|r| r.strip_prefix('#'))
                    .and_then(|f| walk(c.root, f))
                    .and_then(|path| path.last().copied())
                    .filter(|t| t.is_map());
                match inside {
                    Some(t) => (t, false),
                    None => {
                        known = false;
                        continue;
                    }
                }
            }
            None => (n, true),
        };
        let name = def.get("name").and_then(Node::as_str);
        let location = def.get("in").and_then(Node::as_str);
        if own {
            if name.is_none() {
                c.say(&ip, n, "A parameter has a name.");
            }
            match (location, def.get("in")) {
                (Some(l), _) if LOCATIONS.contains(&l) => {}
                (Some(l), Some(v)) => c.say(
                    &format!("{ip}/in"),
                    v,
                    format!(
                        "{l} is not a place for a parameter. Use query, header, path or cookie."
                    ),
                ),
                _ => c.say(
                    &ip,
                    n,
                    "A parameter says where it is: in: query, header, path or cookie.",
                ),
            }
            let required = def.get("required");
            if let Some(r) = required
                && !matches!(r.as_str(), Some("true" | "false"))
            {
                c.say(&format!("{ip}/required"), r, "required is true or false.");
            }
            if location == Some("path") && !super::is_true(required) {
                c.say(&ip, n, "A path parameter has required: true.");
            }
            match (def.get("schema"), def.get("content")) {
                (Some(s), _) => c.schema(&format!("{ip}/schema"), s),
                (None, Some(ct)) => content(c, &format!("{ip}/content"), ct, true),
                (None, None) => c.say(&ip, n, "A parameter has a schema."),
            }
        }
        if let (Some(name), Some(location)) = (name, location) {
            if !seen.insert((name.to_owned(), location.to_owned())) {
                c.say(
                    &ip,
                    n,
                    format!("The parameter {name} in the {location} is listed twice."),
                );
            }
            out.push(Declared {
                name: name.to_owned(),
                location: location.to_owned(),
                pointer: ip,
                node: n,
            });
        }
    }
    known.then_some(out)
}

fn body(c: &mut Check<'_>, p: &str, b: &Node) {
    match b.kind {
        Kind::Map { .. } => {}
        Kind::Alias => return,
        _ => return c.say(p, b, "requestBody is a map with its content."),
    }
    if let Some(r) = b.get("$ref") {
        return c.reference(&format!("{p}/$ref"), r);
    }
    if let Some(r) = b.get("required")
        && !matches!(r.as_str(), Some("true" | "false"))
    {
        c.say(&format!("{p}/required"), r, "required is true or false.");
    }
    match b.get("content") {
        Some(ct) => content(c, &format!("{p}/content"), ct, true),
        None => c.say(
            p,
            b,
            "A request body has content: a map from media types such as application/json to a schema.",
        ),
    }
}

fn responses(c: &mut Check<'_>, p: &str, r: &Node) {
    match r.kind {
        Kind::Map { .. } => {}
        Kind::Alias => return,
        _ => {
            return c.say(
                p,
                r,
                "responses is a map from status codes such as 200 to responses.",
            );
        }
    }
    if r.entries().is_empty() {
        return c.say(p, r, "An operation lists at least one response.");
    }
    for e in r.entries() {
        if c.full() {
            return;
        }
        let rp = format!("{p}/{}", pointer_key(&e.key));
        let v = &e.value;
        if !status_ok(&e.key) {
            c.say(
                &rp,
                v,
                format!(
                    "{} is not a status. Use a code such as 200, a range such as 2XX, or default.",
                    e.key
                ),
            );
        }
        match v.kind {
            Kind::Map { .. } => {}
            Kind::Alias => continue,
            _ => {
                c.say(&rp, v, "A response is a map with a description.");
                continue;
            }
        }
        if let Some(r) = v.get("$ref") {
            c.reference(&format!("{rp}/$ref"), r);
            continue;
        }
        match v.get("description") {
            Some(d) => text(c, &format!("{rp}/description"), d, "description"),
            None => c.say(&rp, v, "A response has a description."),
        }
        if let Some(ct) = v.get("content") {
            content(c, &format!("{rp}/content"), ct, false);
        }
    }
}

fn content(c: &mut Check<'_>, p: &str, ct: &Node, need_one: bool) {
    match ct.kind {
        Kind::Map { .. } => {}
        Kind::Alias => return,
        _ => {
            return c.say(
                p,
                ct,
                "content is a map from media types such as application/json to a schema.",
            );
        }
    }
    if need_one && ct.entries().is_empty() {
        c.say(p, ct, "content lists no media type.");
    }
    for e in ct.entries() {
        let mp = format!("{p}/{}", pointer_key(&e.key));
        if !e.key.contains('/') {
            c.say(
                &mp,
                &e.value,
                format!("{} is not a media type such as application/json.", e.key),
            );
        }
        match e.value.kind {
            Kind::Map { .. } => {}
            Kind::Alias => continue,
            _ => {
                c.say(&mp, &e.value, "A media type is a map with its schema.");
                continue;
            }
        }
        if let Some(s) = e.value.get("schema") {
            c.schema(&format!("{mp}/schema"), s);
        }
    }
}
