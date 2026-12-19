use super::*;

fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
        .collect()
}

const INDEX: &str = r#"
format: kbl-architecture/1
name: KBL
about: Work tracking.
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    about: The fold and its rules.
  - kind: container
    id: tracker
    name: kbl-tracker
    path: tracker/
    uses:
      - to: core
        about: Folds the log it serves.
"#;

const CORE: &str = r#"
format: kbl-architecture/1
in: core
elements:
  - kind: component
    id: work-fold
    name: Work fold
    path: core/src/work_fold.rs
    elements:
      - kind: model
        name: State
        elements:
          - kind: method
            name: work_map
            signature: "pub fn work_map(&self) -> WorkMap"
      - kind: interface
        name: Fold
        uses: [core/graph]
  - kind: component
    id: graph
    name: Graph layout
    path: core/src/graph.rs
    elements:
      - kind: function
        name: layout
"#;

fn sample() -> (Architecture, Vec<Problem>) {
    // Given in the wrong order: a file that adds to `core` before the file
    // that declares it.
    parse(&files(&[("b-core.yaml", CORE), ("a-index.yaml", INDEX)]))
}

#[test]
fn files_join_into_one_tree_with_full_ids() {
    let (a, problems) = sample();
    assert_eq!(problems, vec![]);
    let ids: Vec<&str> = a.elements.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "",
            "core",
            "tracker",
            "core/work-fold",
            "core/work-fold/State",
            "core/work-fold/State/work_map",
            "core/work-fold/Fold",
            "core/graph",
            "core/graph/layout",
        ]
    );
    let sys = a.system().unwrap();
    assert_eq!((sys.name.as_str(), sys.kind), ("KBL", Kind::System));
    assert_eq!(sys.children, ["core", "tracker"]);
    let m = a.get("core/work-fold/State/work_map").unwrap();
    assert_eq!(m.kind, Kind::Method);
    assert_eq!(m.path.as_deref(), Some("core/src/work_fold.rs"));
    assert_eq!(m.symbol.as_deref(), Some("work_map"));
    assert_eq!(m.file, "b-core.yaml");
    let trail: Vec<&str> = a
        .trail("core/work-fold/State/work_map")
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(trail, ["KBL", "kbl-core", "Work fold", "State", "work_map"]);
    assert_eq!(
        a.relations,
        [
            Relation {
                planned: false,
                from: "core/work-fold/Fold".into(),
                to: "core/graph".into(),
                about: None,
            },
            Relation {
                planned: false,
                from: "tracker".into(),
                to: "core".into(),
                about: Some("Folds the log it serves.".into()),
            },
        ]
    );
}

#[test]
fn a_repo_path_maps_to_the_deepest_element_that_names_it() {
    let (a, _) = sample();
    let at = |p: &str| a.at_path(p).map(|e| e.id.as_str());
    assert_eq!(at("core/src/work_fold.rs"), Some("core/work-fold"));
    assert_eq!(at("./core/src/graph.rs"), Some("core/graph"));
    assert_eq!(at("core/src/lib.rs"), Some("core"));
    assert_eq!(at("tracker/src/http.rs"), Some("tracker"));
    assert_eq!(at("app/src/main.rs"), None);

    // A method declared in a file of its own still leaves the file to the
    // module that names it.
    let more = r#"
format: kbl-architecture/1
in: core/work-fold
elements:
  - kind: module
    id: map
    name: Map
    path: core/src/work_fold/map.rs
  - kind: model
    name: Thing
    elements:
      - kind: method
        name: map
        path: core/src/work_fold/map.rs
"#;
    let (a, problems) = parse(&files(&[
        ("a.yaml", INDEX),
        ("b.yaml", CORE),
        ("c.yaml", more),
    ]));
    assert_eq!(problems, vec![]);
    assert_eq!(
        a.at_path("core/src/work_fold/map.rs")
            .map(|e| e.id.as_str()),
        Some("core/work-fold/map")
    );
}

#[test]
fn mistakes_are_named_with_their_file_and_element() {
    let bad = r#"
format: kbl-architecture/1
in: core
elements:
  - kind: method
    name: loose
  - kind: component
    name: Thing
    colour: blue
    path: ../outside
  - kind: component
    id: "has space"
    name: Spaced
  - kind: widget
    name: Odd
  - kind: component
    name: Twice
  - kind: component
    name: Twice
  - kind: component
    name: Signed
    signature: "fn x()"
  - kind: component
    name: Reach
    uses: [nowhere]
"#;
    let (a, problems) = parse(&files(&[("index.yaml", INDEX), ("bad.yaml", bad)]));
    let said: Vec<String> = problems
        .iter()
        .map(|p| {
            format!(
                "{} {}: {}",
                p.file,
                p.element.as_deref().unwrap_or("-"),
                p.message
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            "bad.yaml core/Odd: needs a `kind`: one of container, component, module, interface, model, type, function, method",
            "bad.yaml core/Reach: uses `nowhere`, which no file declares",
            "bad.yaml core/Signed: has a `signature`, which only declared kinds take, and a component is not one",
            "bad.yaml core/Thing: has an unknown key `colour`",
            "bad.yaml core/Thing: has path `../outside`, which leaves the repo",
            "bad.yaml core/Twice: is declared twice",
            "bad.yaml core/has space: has id `has space`; use letters, digits, `_`, `-` and `.`",
            "bad.yaml core/loose: is a method but sits in a container",
        ]
    );
    assert!(a.get("core/Twice").is_some());
    assert!(a.get("core/Thing").is_none());
}

#[test]
fn files_that_disagree_or_dangle_are_named() {
    let other = "format: kbl-architecture/1\nname: Not KBL\n";
    let dangling = "format: kbl-architecture/1\nin: core/nope\nelements: []\n";
    let old = "format: kbl-architecture/0\nname: KBL\n";
    let (_, problems) = parse(&files(&[
        ("a.yaml", INDEX),
        ("b.yaml", other),
        ("c.yaml", dangling),
        ("d.yaml", old),
        ("e.yaml", "format: [\n"),
    ]));
    let said: Vec<String> = problems
        .iter()
        .map(|p| format!("{}: {}", p.file, p.message))
        .collect();
    assert_eq!(said.len(), 4, "{said:?}");
    assert_eq!(
        said[0],
        "b.yaml: names the system `Not KBL`, but a.yaml names it `KBL`"
    );
    assert_eq!(
        said[1],
        "c.yaml: adds to `core/nope`, which no file declares"
    );
    assert_eq!(
        said[2],
        "d.yaml: is `kbl-architecture/0`, not `kbl-architecture/1`"
    );
    assert!(said[3].starts_with("e.yaml: is not YAML"), "{}", said[3]);

    let (a, problems) = parse(&files(&[("x.yaml", "format: kbl-architecture/1\n")]));
    assert_eq!(a.elements, vec![]);
    assert_eq!(problems[0].message, "no file gives the system a `name`");
}

#[test]
fn declarations_are_found_by_the_word_before_the_name() {
    assert!(declares("pub fn work_map(&self)", "work_map"));
    assert!(declares("pub(crate) struct State {", "State"));
    assert!(declares("export interface Store<T> {", "Store"));
    assert!(declares("class Folder:\n  def fold(self):", "fold"));
    assert!(declares(
        "impl State {\n    pub async fn run()",
        "State::run"
    ));
    assert!(!declares("let x = work_map(&s);", "work_map"));
    assert!(!declares("// State is folded", "State"));
    assert!(!declares("fn work_maps()", "work_map"));
}

#[test]
fn a_signature_matches_however_the_formatter_wrapped_it() {
    let code = "impl State {\n    pub fn apply(\n        &mut self,\n        offset: u64,\n        rec: &WorkLogged,\n    ) -> Result<(), Error> {\n";
    assert!(signed(
        code,
        "pub fn apply(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Error>"
    ));
    assert!(signed("pub struct State<B, C> {", "pub struct State<B, C>"));
    assert!(signed(
        "pub trait Store:\n    Send + Sync\n{",
        "pub trait Store: Send + Sync"
    ));
    // A changed argument, return or visibility is a different signature.
    assert!(!signed(
        code,
        "pub fn apply(&mut self, offset: u64) -> Result<(), Error>"
    ));
    assert!(!signed(
        code,
        "pub fn apply(&mut self, offset: u64, rec: &WorkLogged)  -> ()"
    ));
    assert!(!signed("pub(crate) fn x()", "pub fn x()"));
    assert!(!signed("fn x()", "  "));
}

#[test]
fn the_check_names_what_moved_or_went() {
    let (a, problems) = sample();
    assert_eq!(problems, vec![]);
    let repo: BTreeMap<&str, Option<&str>> = [
        ("core", None),
        ("tracker", None),
        (
            "core/src/work_fold.rs",
            Some("pub struct State {}\nimpl State { pub fn work_map(&self) {} }\n"),
        ),
        ("core/src/graph.rs", Some("pub fn layered() {}\n")),
    ]
    .into();
    let mut look = |p: &str| match repo.get(p) {
        None => Found::Missing,
        Some(None) => Found::Dir,
        Some(Some(t)) => Found::File(Some((*t).to_owned())),
    };
    let found = check(&a, &mut look);
    let said: Vec<String> = found
        .iter()
        .map(|p| format!("{}: {}", p.element.as_deref().unwrap_or("-"), p.message))
        .collect();
    assert_eq!(
        said,
        [
            "core/graph/layout: is a function named `layout`, which `core/src/graph.rs` does not declare",
            "core/work-fold/Fold: is an interface named `Fold`, which `core/src/work_fold.rs` does not declare",
            "core/work-fold/State/work_map: has signature `pub fn work_map(&self) -> WorkMap`, which `core/src/work_fold.rs` no longer holds",
        ]
    );

    let mut gone = |_: &str| Found::Missing;
    let said: Vec<String> = check(&a, &mut gone)
        .iter()
        .map(|p| p.element.clone().unwrap_or_default())
        .collect();
    // Children that only inherit a missing path aren't named again.
    assert_eq!(said, ["core", "tracker", "core/graph", "core/work-fold"]);
}

#[test]
fn the_tree_serialises_for_the_app() {
    let (a, _) = sample();
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["elements"][5]["kind"], "method");
    assert_eq!(v["elements"][5]["parent"], "core/work-fold/State");
    assert_eq!(
        v["elements"][5]["signature"],
        "pub fn work_map(&self) -> WorkMap"
    );
    assert_eq!(v["relations"][1]["about"], "Folds the log it serves.");
}

#[test]
fn a_level_lifts_links_to_its_parts_and_what_is_around_it() {
    let (a, _) = sample();
    let top = a.level("").unwrap();
    assert_eq!(top.trail, vec![]);
    let parts: Vec<(&str, Side, u32, usize)> = top
        .parts
        .iter()
        .map(|p| (p.id.as_str(), p.side, p.col, p.inside))
        .collect();
    // tracker uses core, so it sits left of it.
    assert_eq!(
        parts,
        [("tracker", Side::In, 0, 0), ("core", Side::In, 1, 6)]
    );
    assert_eq!(
        top.links,
        [LevelLink {
            from: "tracker".into(),
            to: "core".into(),
            count: 1,
            about: vec!["Folds the log it serves.".into()],
            planned: false,
            violates: vec![],
        }]
    );

    // Inside core: Fold's use of core/graph is drawn between the two parts.
    let core = a.level("core").unwrap();
    let ids: Vec<&str> = core.trail.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(ids, ["KBL"]);
    assert_eq!(
        core.links
            .iter()
            .map(|l| (l.from.as_str(), l.to.as_str()))
            .collect::<Vec<_>>(),
        [("core/work-fold", "core/graph"), ("tracker", "core")]
    );

    // Inside the work fold, core/graph is outside, on the used side.
    let fold = a.level("core/work-fold").unwrap();
    let parts: Vec<(&str, Side)> = fold.parts.iter().map(|p| (p.id.as_str(), p.side)).collect();
    assert_eq!(
        parts,
        [
            ("core/work-fold/Fold", Side::In),
            ("core/work-fold/State", Side::In),
            ("core/graph", Side::Used),
        ]
    );
    assert_eq!(fold.links.len(), 1);
    assert_eq!(fold.links[0].from, "core/work-fold/Fold");

    // The tracker's own use of core is drawn to core's edge.
    let tracker_side: Vec<(&str, &str)> = core
        .links
        .iter()
        .map(|l| (l.from.as_str(), l.to.as_str()))
        .collect();
    assert!(
        tracker_side.contains(&("tracker", "core")),
        "{tracker_side:?}"
    );

    // A leaf, with its own uses and users.
    let leaf = a.level("core/work-fold/Fold").unwrap();
    // A leaf has nothing inside; what it uses still shows around it.
    assert!(leaf.parts.iter().all(|p| p.side != Side::In));
    assert_eq!(leaf.parts.len(), 1);
    assert_eq!(leaf.uses[0].id, "core/graph");
    let core_level = a.level("core").unwrap();
    assert_eq!(core_level.used_by[0].id, "tracker");
    assert!(a.level("nope").is_none());
}

#[test]
fn aliases_and_deep_nesting_are_refused_before_loading() {
    // Each line copies the one before it nine times: loaded, the last holds
    // nine to the eighth strings.
    let mut laughs = String::from("format: kbl-architecture/1\nname: KBL\na: &a [\"lol\"]\n");
    for (i, prev) in ('b'..='i').zip('a'..) {
        let refs = vec![format!("*{prev}"); 9].join(", ");
        laughs.push_str(&format!("{i}: &{i} [{refs}]\n"));
    }
    let deep = format!(
        "format: kbl-architecture/1\nname: KBL\nx: {}{}\n",
        "[".repeat(MAX_DEPTH + 5),
        "]".repeat(MAX_DEPTH + 5)
    );
    let (arch, problems) = parse(&files(&[("laughs.yaml", &laughs), ("deep.yaml", &deep)]));
    assert!(arch.elements.is_empty());
    let said: Vec<_> = problems
        .iter()
        .map(|p| (p.file.as_str(), p.message.as_str()))
        .collect();
    assert!(said.contains(&(
        "laughs.yaml",
        "uses an alias (`*name`); these files hold no aliases"
    )));
    assert!(said.contains(&("deep.yaml", "nests deeper than 32 levels")));
}

#[test]
fn parts_that_use_each_other_sit_side_by_side() {
    let text = r#"
format: kbl-architecture/1
name: Loop
elements:
  - kind: container
    id: c
    name: C
    elements:
      - kind: component
        id: a
        name: A
        uses:
          - to: c/b
      - kind: component
        id: b
        name: B
        uses:
          - to: c/a
          - to: c/d
      - kind: component
        id: d
        name: D
      - kind: component
        id: e
        name: E
"#;
    let (a, problems) = parse(&files(&[("loop.yaml", text)]));
    assert_eq!(problems, vec![]);
    let level = a.level("c").unwrap();
    let cols: Vec<(&str, u32)> = level.parts.iter().map(|p| (p.id.as_str(), p.col)).collect();
    // The cycle between a and b drops one link, so d is two columns in,
    // not pushed on by a and b taking turns.
    assert_eq!(cols, [("c/a", 0), ("c/e", 0), ("c/b", 1), ("c/d", 2)]);
}
