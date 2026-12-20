//! A repo's architecture as files its workers keep: `architecture/*.yaml`.
//!
//! The files describe the software in C4's levels, a system made of
//! containers made of components, and go one level further down to the code:
//! the modules, interfaces, models, types, functions and methods a component
//! is made of, each with the file it lives in and, for functions and
//! methods, its signature. Elements say what they use, so the files hold the
//! links between parts as well as the parts.
//!
//! Workers keep the files current in the same change as the code. [`check`]
//! reads them against the repo and names every path that no longer exists
//! and every name that is no longer declared where the file says, so a stale
//! description fails CI instead of drifting. Nothing here is computed from
//! the code: an indexer can say what calls what, but only the people and
//! agents who build the software can say what the parts are for.
//!
//! The format, `kbl-architecture/1`:
//!
//! ```yaml
//! format: kbl-architecture/1
//! name: KBL
//! about: Work tracking for people and agents building software together.
//! elements:
//!   - kind: container
//!     id: core
//!     name: kbl-core
//!     path: core/
//!     about: Records, the fold and every rule the other crates share.
//!     uses:
//!       - felix
//!     elements:
//!       - kind: component
//!         id: work-fold
//!         name: Work fold
//!         path: core/src/work_fold.rs
//!         elements:
//!           - kind: model
//!             name: State
//!             elements:
//!               - kind: method
//!                 name: work_map
//!                 signature: "pub fn work_map(&self, overlaps: &[Overlap]) -> WorkMap"
//! ```
//!
//! A file may start with `in: <id>` to add its elements under an element
//! another file declares, so each container can have a file of its own.
//! Every element's full id is its parent's id, a `/` and its own `id` (its
//! name when it has none), and `uses` names other elements by full id,
//! either as a bare id or as `{to, about}`. An element without a `path`
//! lives where its parent does.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use yaml_rust2::{Yaml, YamlLoader};

/// The value every file's `format` key holds.
pub const FORMAT: &str = "kbl-architecture/1";
/// The directory, from the repo root, that holds the files.
pub const DIR: &str = "architecture";
/// The most bytes one file may hold.
pub const MAX_FILE_BYTES: usize = 1 << 20;
/// The most files read from [`DIR`].
pub const MAX_FILES: usize = 256;
/// The most elements all files together may declare.
pub const MAX_ELEMENTS: usize = 20_000;
/// The most bytes all files together may hold when they travel: what ingest
/// reads from a repo and sends to the tracker.
pub const MAX_TOTAL_BYTES: usize = 4 << 20;
/// The most segments a file's path under [`DIR`] may have: `a/b/c/x.yaml`.
pub const MAX_PATH_SEGMENTS: usize = 4;
/// The most bytes a file's path under [`DIR`] may have.
pub const MAX_PATH_BYTES: usize = 200;

/// Whether `path`, under [`DIR`], names a file the format reads: plain
/// segments of letters, digits, `.`, `_` and `-`, none a dot segment, at
/// most [`MAX_PATH_SEGMENTS`] of them, ending in `.yaml` or `.yml`. Ingest
/// reads only such files and the tracker takes no other, so `arch check`
/// refuses any other name rather than let CI pass a file the map never sees.
pub fn file_path_ok(path: &str) -> bool {
    let plain = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    path.len() <= MAX_PATH_BYTES
        && path.split('/').count() <= MAX_PATH_SEGMENTS
        && path.split('/').all(plain)
        && (path.ends_with(".yaml") || path.ends_with(".yml"))
}

/// How deep a file's maps and lists may nest. The format needs a handful of
/// levels; a file nested thousands deep is refused before it is loaded.
pub const MAX_DEPTH: usize = 32;

/// What an element is. The first three are C4's levels; the rest are code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The whole software; the root, from the files' `name`.
    System,
    /// Something that runs or ships on its own: a service, an app, a crate.
    Container,
    /// A part of a container with one job.
    Component,
    /// A file or namespace of code.
    Module,
    /// A trait, interface or protocol.
    Interface,
    /// A type that carries data: a record, a row, a message, a schema.
    Model,
    /// Any other type: an enum, an alias, a type with behaviour.
    Type,
    /// A free function.
    Function,
    /// A function on an interface, model or type.
    Method,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::System,
        Kind::Container,
        Kind::Component,
        Kind::Module,
        Kind::Interface,
        Kind::Model,
        Kind::Type,
        Kind::Function,
        Kind::Method,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Kind::System => "system",
            Kind::Container => "container",
            Kind::Component => "component",
            Kind::Module => "module",
            Kind::Interface => "interface",
            Kind::Model => "model",
            Kind::Type => "type",
            Kind::Function => "function",
            Kind::Method => "method",
        }
    }

    /// The kind with its article: "a model", "an interface".
    pub fn with_article(self) -> String {
        let a = if self == Kind::Interface { "an" } else { "a" };
        format!("{a} {}", self.key())
    }

    pub fn from_key(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == s)
    }

    /// True for the kinds that name something declared in a file.
    pub fn declared(self) -> bool {
        matches!(
            self,
            Kind::Interface | Kind::Model | Kind::Type | Kind::Function | Kind::Method
        )
    }

    /// The kinds an element of this kind may hold.
    pub fn holds(self) -> &'static [Kind] {
        match self {
            Kind::System => &[Kind::Container],
            Kind::Container => &[Kind::Component],
            Kind::Component | Kind::Module => &[
                Kind::Module,
                Kind::Interface,
                Kind::Model,
                Kind::Type,
                Kind::Function,
            ],
            Kind::Interface | Kind::Model | Kind::Type => &[Kind::Method],
            Kind::Function | Kind::Method => &[],
        }
    }
}

/// One part of the software.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Element {
    /// The full id: the parent's id, `/`, and the element's own key. The
    /// system's id is empty.
    pub id: String,
    pub kind: Kind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Where the element lives, from the repo root: its own `path`, or its
    /// parent's. A path ending in `/` is a directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// For a declared kind, the name to find declared at `path`: its
    /// `symbol`, or its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    /// The file under [`DIR`] that declares it.
    #[serde(default)]
    pub file: String,
    /// Planned or retiring; built and staying when None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ElementState>,
}

/// One element using another.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Relation {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// A use meant to come, not yet in the code: `arch calls` counts it
    /// neither backed nor unbacked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub planned: bool,
}

/// Something wrong with the files, or between the files and the repo.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Problem {
    /// The file under [`DIR`] it is in.
    pub file: String,
    /// The element it is about, when it is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    pub message: String,
}

/// The files read together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Architecture {
    /// Every element, the system first, each before its children.
    pub elements: Vec<Element>,
    #[serde(default)]
    pub relations: Vec<Relation>,
    /// Which parts must never use which, from every file's `rules`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
}

/// Whether `id` is `of` or sits inside it.
fn under(id: &str, of: &str) -> bool {
    id == of
        || id
            .strip_prefix(of)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl Architecture {
    pub fn get(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    /// The system: the root every other element is under.
    pub fn system(&self) -> Option<&Element> {
        self.elements.first().filter(|e| e.kind == Kind::System)
    }

    /// The elements from the system down to `id`, both included.
    pub fn trail(&self, id: &str) -> Vec<&Element> {
        let mut out = Vec::new();
        let mut at = self.get(id);
        while let Some(e) = at {
            out.push(e);
            at = e.parent.as_deref().and_then(|p| self.get(p));
        }
        out.reverse();
        out
    }

    /// The deepest element that a repo path falls in: the one whose own path
    /// is the file itself, or the longest directory that holds it. Elements
    /// that only inherit their parent's path don't count, so a file maps to
    /// the module or component that names it, not to every method inside,
    /// and a module or component beats a type or method that names the same
    /// file.
    pub fn at_path(&self, path: &str) -> Option<&Element> {
        let path = path.trim_start_matches("./");
        let mut best: Option<(&Element, usize)> = None;
        for e in &self.elements {
            let Some(own) = e.path.as_deref() else {
                continue;
            };
            if e.parent
                .as_deref()
                .and_then(|p| self.get(p))
                .and_then(|p| p.path.as_deref())
                == Some(own)
            {
                continue;
            }
            let fits = own == path || (own.ends_with('/') && path.starts_with(own));
            // Between two that name the same path, a component or module
            // beats a type or method declared there, then the deeper wins.
            let rank = |x: &Element| (!x.kind.declared(), x.id.matches('/').count());
            let deeper = best
                .is_none_or(|(b, len)| own.len() > len || (own.len() == len && rank(e) > rank(b)));
            if fits && deeper {
                best = Some((e, own.len()));
            }
        }
        best.map(|(e, _)| e)
    }
}

/// Counts what [`screen`] refuses as the parser reads a file.
#[derive(Default)]
struct Screen {
    depth: usize,
    deepest: usize,
    alias: bool,
}

impl yaml_rust2::parser::MarkedEventReceiver for Screen {
    fn on_event(&mut self, ev: yaml_rust2::parser::Event, _: yaml_rust2::scanner::Marker) {
        use yaml_rust2::parser::Event;
        match ev {
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                self.depth += 1;
                self.deepest = self.deepest.max(self.depth);
            }
            Event::SequenceEnd | Event::MappingEnd => self.depth = self.depth.saturating_sub(1),
            Event::Alias(_) => self.alias = true,
            _ => {}
        }
    }
}

/// Refuses, before a file is loaded, what would make loading it costly: an
/// alias, which the loader copies in place (a few lines can copy themselves
/// into gigabytes), and nesting past [`MAX_DEPTH`]. The files come from a
/// repo and are read by the tracker, so a file must cost what its bytes do.
fn screen(text: &str) -> Result<(), String> {
    let mut s = Screen::default();
    // A file that is not YAML is reported by the loader, in its words.
    let _ = yaml_rust2::parser::Parser::new_from_str(text).load(&mut s, true);
    if s.alias {
        return Err("uses an alias (`*name`); these files hold no aliases".into());
    }
    if s.deepest > MAX_DEPTH {
        return Err(format!("nests deeper than {MAX_DEPTH} levels"));
    }
    Ok(())
}

/// Reads the files, each as its path under [`DIR`] and its text. Problems in
/// one element skip that element and what it holds; the rest is kept.
pub fn parse(files: &[(String, String)]) -> (Architecture, Vec<Problem>) {
    let mut b = Builder::default();
    let mut docs: Vec<(String, Yaml)> = Vec::new();
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    for (file, text) in sorted.into_iter().take(MAX_FILES) {
        if text.len() > MAX_FILE_BYTES {
            b.problem(file, None, format!("is over {MAX_FILE_BYTES} bytes"));
            continue;
        }
        if let Err(why) = screen(text) {
            b.problem(file, None, why);
            continue;
        }
        match YamlLoader::load_from_str(text) {
            Ok(mut d) if d.len() == 1 => docs.push((file.clone(), d.remove(0))),
            Ok(d) if d.is_empty() => b.problem(file, None, "is empty".into()),
            Ok(_) => b.problem(file, None, "holds more than one document".into()),
            Err(e) => b.problem(file, None, format!("is not YAML: {e}")),
        }
    }
    if files.len() > MAX_FILES {
        b.problem(
            DIR,
            None,
            format!(
                "has {} files; only the first {MAX_FILES} are read",
                files.len()
            ),
        );
    }

    // The system comes from the files with a `name`, which must agree.
    let mut name: Option<(String, String)> = None;
    let mut about: Option<String> = None;
    let mut todo: Vec<(String, Option<String>, Vec<Yaml>)> = Vec::new();
    for (file, doc) in docs {
        let Some(top) = doc.as_hash() else {
            b.problem(&file, None, "is not a mapping".into());
            continue;
        };
        for k in top.keys() {
            let k = k.as_str().unwrap_or("");
            if !["format", "name", "about", "in", "elements", "rules"].contains(&k) {
                b.problem(&file, None, format!("has an unknown key `{k}`"));
            }
        }
        match doc["format"].as_str() {
            Some(FORMAT) => {}
            Some(other) => {
                b.problem(&file, None, format!("is `{other}`, not `{FORMAT}`"));
                continue;
            }
            None => {
                b.problem(&file, None, format!("needs `format: {FORMAT}`"));
                continue;
            }
        }
        if let Some(n) = doc["name"].as_str() {
            match &name {
                Some((had, from)) if had != n => b.problem(
                    &file,
                    None,
                    format!("names the system `{n}`, but {from} names it `{had}`"),
                ),
                Some(_) => {}
                None => {
                    name = Some((n.to_owned(), file.clone()));
                    about = doc["about"].as_str().map(str::to_owned);
                }
            }
        }
        match &doc["rules"] {
            Yaml::Array(list) => {
                for r in list {
                    b.rule(&file, r);
                }
            }
            Yaml::BadValue | Yaml::Null => {}
            _ => b.problem(&file, None, "has `rules` that is not a list".into()),
        }
        let under = doc["in"].as_str().map(str::to_owned);
        let elements = match &doc["elements"] {
            Yaml::Array(a) => a.clone(),
            Yaml::BadValue | Yaml::Null => Vec::new(),
            _ => {
                b.problem(&file, None, "has `elements` that is not a list".into());
                continue;
            }
        };
        todo.push((file, under, elements));
    }

    let Some((name, _)) = name else {
        if !files.is_empty() {
            b.problem(DIR, None, "no file gives the system a `name`".into());
        }
        return b.done();
    };
    b.push(Element {
        id: String::new(),
        kind: Kind::System,
        name,
        about,
        path: None,
        symbol: None,
        signature: None,
        parent: None,
        children: Vec::new(),
        file: String::new(),
        state: None,
    });

    // Files with `in` wait until the element they extend exists.
    loop {
        let before = todo.len();
        let mut left = Vec::new();
        for (file, under, elements) in todo {
            let parent = under.clone().unwrap_or_default();
            if b.index.contains_key(&parent) {
                for e in &elements {
                    b.element(&file, &parent, e);
                }
            } else {
                left.push((file, under, elements));
            }
        }
        todo = left;
        if todo.is_empty() || todo.len() == before {
            break;
        }
    }
    for (file, under, _) in todo {
        let under = under.unwrap_or_default();
        b.problem(
            &file,
            None,
            format!("adds to `{under}`, which no file declares"),
        );
    }
    b.resolve_uses();
    b.check_rules();
    b.done()
}

#[derive(Default)]
struct Builder {
    arch: Architecture,
    index: BTreeMap<String, usize>,
    uses: Vec<(String, String, String, Option<String>, bool)>,
    problems: Vec<Problem>,
}

const ELEMENT_KEYS: [&str; 10] = [
    "state",
    "kind",
    "id",
    "name",
    "about",
    "path",
    "symbol",
    "signature",
    "uses",
    "elements",
];

impl Builder {
    fn problem(&mut self, file: &str, element: Option<&str>, message: String) {
        self.problems.push(Problem {
            file: file.to_owned(),
            element: element.map(str::to_owned),
            message,
        });
    }

    fn push(&mut self, e: Element) {
        self.index.insert(e.id.clone(), self.arch.elements.len());
        if let Some(p) = e.parent.as_deref().and_then(|p| self.index.get(p)) {
            let p = *p;
            self.arch.elements[p].children.push(e.id.clone());
        }
        self.arch.elements.push(e);
    }

    fn element(&mut self, file: &str, parent: &str, y: &Yaml) {
        let at = |b: &Self| {
            if parent.is_empty() {
                "the top level".to_owned()
            } else {
                format!("`{}`", b.arch.elements[b.index[parent]].id)
            }
        };
        let Some(h) = y.as_hash() else {
            let where_ = at(self);
            self.problem(
                file,
                None,
                format!("has an element in {where_} that is not a mapping"),
            );
            return;
        };
        let name = y["name"].as_str().map(str::trim).unwrap_or("").to_owned();
        let key = y["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| name.clone());
        let id = if parent.is_empty() {
            key.clone()
        } else {
            format!("{parent}/{key}")
        };
        if name.is_empty() {
            let where_ = at(self);
            self.problem(
                file,
                None,
                format!("has an element in {where_} with no `name`"),
            );
            return;
        }
        if !valid_key(&key) {
            self.problem(
                file,
                Some(&id),
                format!("has id `{key}`; use letters, digits, `_`, `-` and `.`"),
            );
            return;
        }
        for k in h.keys() {
            let k = k.as_str().unwrap_or("");
            if !ELEMENT_KEYS.contains(&k) {
                self.problem(file, Some(&id), format!("has an unknown key `{k}`"));
            }
        }
        let Some(kind) = y["kind"].as_str().and_then(Kind::from_key) else {
            let list: Vec<&str> = Kind::ALL[1..].iter().map(|k| k.key()).collect();
            self.problem(
                file,
                Some(&id),
                format!("needs a `kind`: one of {}", list.join(", ")),
            );
            return;
        };
        let (up_kind, up_path, up_state) = {
            let up = &self.arch.elements[self.index[parent]];
            (up.kind, up.path.clone(), up.state)
        };
        if !up_kind.holds().contains(&kind) {
            self.problem(
                file,
                Some(&id),
                format!(
                    "is {} but sits in {}",
                    kind.with_article(),
                    up_kind.with_article()
                ),
            );
            return;
        }
        if self.index.contains_key(&id) {
            self.problem(file, Some(&id), "is declared twice".into());
            return;
        }
        if self.arch.elements.len() >= MAX_ELEMENTS {
            self.problem(file, Some(&id), format!("is past {MAX_ELEMENTS} elements"));
            return;
        }
        let state = match &y["state"] {
            Yaml::BadValue | Yaml::Null => None,
            v => match v.as_str().and_then(ElementState::from_key) {
                Some(s) if ElementState::allowed_on(kind) => Some(s),
                Some(_) => {
                    self.problem(
                        file,
                        Some(&id),
                        format!(
                            "has a `state`, which only containers, components, modules and \
                             interfaces take, and {} is not one",
                            kind.with_article()
                        ),
                    );
                    None
                }
                None => {
                    self.problem(
                        file,
                        Some(&id),
                        "has a `state` that is not `planned` or `retiring`".into(),
                    );
                    None
                }
            },
        };
        // What sits in a planned part is planned too, so nothing in one can
        // be on its way out.
        let planned_up = up_state == Some(ElementState::Planned);
        if planned_up && state == Some(ElementState::Retiring) {
            self.problem(
                file,
                Some(&id),
                "is retiring, but sits in a planned part, which is not built yet".into(),
            );
        }
        let state = if planned_up {
            Some(ElementState::Planned)
        } else {
            state
        };
        let own_path = match y["path"].as_str().map(clean_path) {
            Some(Ok(p)) => Some(p),
            Some(Err(why)) => {
                self.problem(file, Some(&id), why);
                return;
            }
            None => None,
        };
        let path = own_path.or(up_path);
        let symbol = if kind.declared() {
            Some(
                y["symbol"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| name.clone()),
            )
        } else {
            None
        };
        if kind.declared() && path.is_none() && state != Some(ElementState::Planned) {
            self.problem(
                file,
                Some(&id),
                "needs a `path`, or a parent with one, to say where it is declared".into(),
            );
        }
        let signature = y["signature"].as_str().map(str::to_owned);
        if signature.is_some() && !kind.declared() {
            self.problem(
                file,
                Some(&id),
                format!(
                    "has a `signature`, which only declared kinds take, and {} is not one",
                    kind.with_article()
                ),
            );
        }
        self.push(Element {
            id: id.clone(),
            kind,
            name,
            about: y["about"].as_str().map(|s| s.trim().to_owned()),
            path,
            symbol,
            signature,
            parent: Some(parent.to_owned()),
            children: Vec::new(),
            file: file.to_owned(),
            state,
        });
        match &y["uses"] {
            Yaml::Array(list) => {
                for u in list {
                    let (to, about, planned) = match u {
                        Yaml::String(s) => (s.clone(), None, false),
                        Yaml::Hash(_) => {
                            match u["to"].as_str() {
                                Some(t) => {
                                    let planned = match &u["state"] {
                                        Yaml::BadValue | Yaml::Null => false,
                                        v if v.as_str() == Some("planned") => true,
                                        _ => {
                                            self.problem(
                                            file,
                                            Some(&id),
                                            format!("has a use of `{t}` whose `state` is not `planned`"),
                                        );
                                            false
                                        }
                                    };
                                    (
                                        t.to_owned(),
                                        u["about"].as_str().map(str::to_owned),
                                        planned,
                                    )
                                }
                                None => {
                                    self.problem(file, Some(&id), "has a use with no `to`".into());
                                    continue;
                                }
                            }
                        }
                        _ => {
                            self.problem(file, Some(&id), "has a use that is not an id".into());
                            continue;
                        }
                    };
                    self.uses
                        .push((file.to_owned(), id.clone(), to, about, planned));
                }
            }
            Yaml::BadValue | Yaml::Null => {}
            _ => self.problem(file, Some(&id), "has `uses` that is not a list".into()),
        }
        match &y["elements"] {
            Yaml::Array(list) => {
                for c in list {
                    self.element(file, &id, c);
                }
            }
            Yaml::BadValue | Yaml::Null => {}
            _ => self.problem(file, Some(&id), "has `elements` that is not a list".into()),
        }
    }

    fn resolve_uses(&mut self) {
        let mut seen = BTreeSet::new();
        for (file, from, to, about, planned) in std::mem::take(&mut self.uses) {
            if !self.index.contains_key(&to) || to.is_empty() {
                self.problem(
                    &file,
                    Some(&from),
                    format!("uses `{to}`, which no file declares"),
                );
                continue;
            }
            if to == from {
                self.problem(&file, Some(&from), "uses itself".into());
                continue;
            }
            if seen.insert((from.clone(), to.clone())) {
                self.arch.relations.push(Relation {
                    from,
                    to,
                    about,
                    planned,
                });
            }
        }
        self.arch.relations.sort();
    }

    fn rule(&mut self, file: &str, y: &Yaml) {
        if self.arch.rules.len() >= MAX_RULES {
            self.problem(
                file,
                None,
                format!("has more than {MAX_RULES} rules in all"),
            );
            return;
        }
        let Some(h) = y.as_hash() else {
            self.problem(file, None, "has a rule that is not a mapping".into());
            return;
        };
        for k in h.keys() {
            let k = k.as_str().unwrap_or("");
            if !["deny", "uses", "about"].contains(&k) {
                self.problem(file, None, format!("has a rule with an unknown key `{k}`"));
            }
        }
        let (Some(deny), Some(uses)) = (rules::patterns(&y["deny"]), rules::patterns(&y["uses"]))
        else {
            self.problem(
                file,
                None,
                "has a rule that needs `deny` and `uses`, each a pattern or a list of them".into(),
            );
            return;
        };
        if deny.is_empty()
            || uses.is_empty()
            || deny.len() > MAX_RULE_PATTERNS
            || uses.len() > MAX_RULE_PATTERNS
        {
            self.problem(
                file,
                None,
                format!("has a rule with no patterns, or over {MAX_RULE_PATTERNS} on a side"),
            );
            return;
        }
        if let Some(why) = deny
            .iter()
            .chain(&uses)
            .find_map(|p| rules::pattern_problem(p))
        {
            self.problem(file, None, why);
            return;
        }
        let about = y["about"].as_str().map(|s| s.trim().to_owned());
        if about.as_ref().is_some_and(|a| a.len() > MAX_RULE_ABOUT) {
            self.problem(
                file,
                None,
                format!("has a rule whose `about` is over {MAX_RULE_ABOUT} bytes"),
            );
            return;
        }
        self.arch.rules.push(Rule {
            deny,
            uses,
            about,
            file: file.to_owned(),
        });
    }

    /// A pattern that matches no element is a rule gone stale.
    fn check_rules(&mut self) {
        let mut stale = Vec::new();
        for r in &self.arch.rules {
            for p in r.deny.iter().chain(&r.uses) {
                if !self
                    .arch
                    .elements
                    .iter()
                    .any(|e| rules::pattern_matches(p, &e.id))
                {
                    stale.push((r.file.clone(), p.clone()));
                }
            }
        }
        for (file, p) in stale {
            self.problem(
                &file,
                None,
                format!("has a rule pattern `{p}` that matches no element"),
            );
        }
    }

    fn done(mut self) -> (Architecture, Vec<Problem>) {
        self.problems.sort();
        (self.arch, self.problems)
    }
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k != "."
        && k != ".."
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A path from the repo root, with `./` and `\` tidied; one that leaves the
/// repo is refused.
fn clean_path(p: &str) -> Result<String, String> {
    let p = p.trim().replace('\\', "/");
    let dir = p.ends_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(format!("has path `{p}`, which leaves the repo"));
                }
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return Ok("./".into());
    }
    let mut out = parts.join("/");
    if dir {
        out.push('/');
    }
    Ok(out)
}

/// What [`check`] finds at a path.
pub enum Found {
    Missing,
    Dir,
    /// A file and its text, when it is text and not too big to read.
    File(Option<String>),
}

/// Files whose declarations [`declares`] understands; in any other file a
/// name is looked for as a word.
const CODE_EXTENSIONS: [&str; 16] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "py", "go", "java", "kt", "swift", "cs", "rb", "scala",
    "c", "h",
];

/// Words that start a declaration in the languages above.
const DECLARE: [&str; 22] = [
    "fn",
    "struct",
    "enum",
    "trait",
    "type",
    "union",
    "mod",
    "const",
    "static",
    "class",
    "interface",
    "def",
    "func",
    "function",
    "record",
    "protocol",
    "object",
    "val",
    "var",
    "let",
    "typedef",
    "namespace",
];

/// True when `text` has `name` right after a declaring word, as in
/// `pub fn name(` or `export interface name {`. A name with `::` or `.` is
/// read by its last part.
pub fn declares(text: &str, name: &str) -> bool {
    let name = name.rsplit([':', '.']).next().unwrap_or(name);
    if name.is_empty() {
        return false;
    }
    let mut prev: Option<&str> = None;
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.is_empty() {
            continue;
        }
        if word == name && prev.is_some_and(|p| DECLARE.contains(&p)) {
            return true;
        }
        prev = Some(word);
    }
    false
}

/// True when `text` holds `signature`, read without white space and without
/// the trailing comma a formatter adds when it wraps a list, so
/// `fn f(a: A, b: B)` matches the same function wrapped over four lines.
pub fn signed(text: &str, signature: &str) -> bool {
    let tight = |s: &str| {
        let mut out: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        for close in [")", ">", "}", "]"] {
            out = out.replace(&format!(",{close}"), close);
        }
        out
    };
    let sig = tight(signature);
    !sig.is_empty() && tight(text).contains(&sig)
}

fn is_word(text: &str, name: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .any(|w| w == name)
}

/// Reads the files against the repo through `look`, which says what is at a
/// path from the root: every element's own path must exist, a directory
/// where it ends in `/`, and every declared kind's name must be declared in
/// its file.
pub fn check(arch: &Architecture, look: &mut dyn FnMut(&str) -> Found) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<String, Found> = BTreeMap::new();
    for e in &arch.elements {
        let Some(path) = e.path.as_deref() else {
            continue;
        };
        // A planned part need not exist yet.
        if path == "./" || e.state == Some(ElementState::Planned) {
            continue;
        }
        let found = seen
            .entry(path.to_owned())
            .or_insert_with(|| look(path.trim_end_matches('/')));
        let problem = |message: String| Problem {
            file: e.file.clone(),
            element: Some(e.id.clone()),
            message,
        };
        let inherited = e
            .parent
            .as_deref()
            .and_then(|p| arch.get(p))
            .and_then(|p| p.path.as_deref())
            == Some(path);
        match found {
            Found::Missing => {
                if !inherited {
                    out.push(problem(format!("names `{path}`, which is not in the repo")));
                }
                continue;
            }
            Found::Dir if !path.ends_with('/') => {
                if !inherited {
                    out.push(problem(format!(
                        "names `{path}`, which is a directory; end it with `/`"
                    )));
                }
                continue;
            }
            Found::File(_) if path.ends_with('/') => {
                if !inherited {
                    out.push(problem(format!("names `{path}/`, which is a file")));
                }
                continue;
            }
            _ => {}
        }
        let (Some(symbol), Found::File(text)) = (e.symbol.as_deref(), &*found) else {
            if let (Some(_), Found::Dir) = (e.symbol.as_deref(), &*found) {
                out.push(problem(format!(
                    "is {} in `{path}`, a directory; give it the file it is declared in",
                    e.kind.with_article()
                )));
            }
            continue;
        };
        let Some(text) = text else {
            continue;
        };
        let code = path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| CODE_EXTENSIONS.contains(&ext));
        let there = if code {
            declares(text, symbol)
        } else {
            is_word(text, symbol)
        };
        if !there {
            out.push(problem(format!(
                "is {} named `{symbol}`, which `{path}` does not declare",
                e.kind.with_article()
            )));
        } else if let Some(sig) = e.signature.as_deref().filter(|s| !signed(text, s)) {
            out.push(problem(format!(
                "has signature `{sig}`, which `{path}` no longer holds"
            )));
        }
    }
    out.sort();
    out
}

mod calls;
mod diff;
mod drift;
mod hotspots;
mod level;
mod place;
mod rules;
mod slice;
mod structure;

pub use calls::{Calls, MAX_EXAMPLES, Unbacked, Undeclared, Undescribed, Unlinked};
pub use diff::{Added, Delta, DeltaCounts, Link, MAX_DELTA_ENTRIES, Moved, diff};
pub use drift::{Drift, DriftCounts, DriftPart, MAX_DRIFT_PARTS};
pub use hotspots::{
    Done, FOLLOWUP_DAYS, Heat, Hotspot, Hotspots, MAX_HOT_EXAMPLES, MAX_HOT_ROOTS, MIN_SAMPLE,
};
pub use level::{Crumb, Level, LevelLink, LevelRule, MAX_LEVEL_PARTS, Part, Side};
pub use place::{
    By, MAX_FROM, MAX_PLACED_ITEMS, MAX_SPOTS, Placed, Places, Spot, Unplaced, Why, Work,
};
pub use rules::{
    ElementState, MAX_PATTERN_BYTES, MAX_RULE_ABOUT, MAX_RULE_PATTERNS, MAX_RULES, Rule, Violation,
    applies, pattern_matches,
};
pub use slice::{
    Cut, MAX_SLICE_ABOUT, MAX_SLICE_BYTES, MAX_SLICE_ELEMENTS, MAX_SLICE_LINKS,
    MAX_SLICE_SIGNATURE, Role, Slice, SliceElement, SliceLink, SliceUnplaced,
};
pub use structure::{
    Edge, MAX_STRUCTURE_EDGES, MAX_STRUCTURE_ELEMENTS, MAX_STRUCTURE_PARTS, Structure, lift,
    structure,
};

#[cfg(test)]
mod tests;
