use std::collections::BTreeMap;

use super::*;
use crate::architecture::parse;
use crate::content::Content;
use crate::names::Key;
use crate::overlap::FILES_ENTRY;
use crate::work::{Actor, WorkLogged, WorkRecord};
use crate::work_fold::fold;

const ARCH: &str = r#"
format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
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
              - kind: method
                name: apply
      - kind: component
        id: graph
        name: Graph layout
        path: core/src/graph.rs
        elements:
          - kind: function
            name: layout
          - kind: function
            name: apply
  - kind: container
    id: app
    name: kbl-app
    path: app/
    elements:
      - kind: component
        id: ui
        name: Interface
        path: app/src/ui/
"#;

fn arch() -> Architecture {
    let (a, problems) = parse(&[("kbl.yaml".to_owned(), ARCH.to_owned())]);
    assert_eq!(problems, vec![]);
    a
}

fn id(s: &str) -> ItemId {
    ItemId::new(s).unwrap()
}

fn work(item: &str, files: &[&str], code: &[&str]) -> Work {
    Work {
        item: id(item),
        title: item.to_owned(),
        stage: Some(Stage::Ready),
        files: files.iter().map(|f| (*f).to_owned()).collect(),
        code: code.iter().map(|c| (*c).to_owned()).collect(),
    }
}

fn place_of(a: &Architecture, path: &str) -> Option<String> {
    a.place_path(path).map(|e| e.id.clone())
}

#[test]
fn a_path_goes_to_the_element_it_falls_in() {
    let a = arch();
    assert_eq!(
        place_of(&a, "core/src/graph.rs").as_deref(),
        Some("core/graph")
    );
    assert_eq!(
        place_of(&a, "app/src/ui/arch.rs").as_deref(),
        Some("app/ui")
    );
    assert_eq!(place_of(&a, "core/Cargo.toml").as_deref(), Some("core"));
    assert_eq!(place_of(&a, "./").as_deref(), Some(""));
    // A directory above the elements goes to what holds everything in it.
    assert_eq!(place_of(&a, "core/src/").as_deref(), Some("core"));
    assert_eq!(place_of(&a, "docs/architecture.md"), None);
    assert_eq!(place_of(&a, "docs/"), None);
}

#[test]
fn a_symbol_goes_to_the_declared_element_of_its_name() {
    let a = arch();
    let at = |s: &str| a.place_symbol(s).map(|e| e.id.clone());
    assert_eq!(at("layout").as_deref(), Some("core/graph/layout"));
    // SCIP symbols are read by their descriptor.
    assert_eq!(
        at("rust-analyzer cargo kbl-core 0.1.0 work_fold/State#work_map().").as_deref(),
        Some("core/work-fold/State/work_map")
    );
    // rust-analyzer's form for a method names its type in brackets.
    assert_eq!(
        at("rust-analyzer cargo kbl-core 0.5.0 work_fold/work_map/impl#[State]work_map().")
            .as_deref(),
        Some("core/work-fold/State/work_map")
    );
    assert_eq!(
        at("rust-analyzer cargo kbl-core 0.5.0 work_fold/impl#[State][Debug]apply().").as_deref(),
        Some("core/work-fold/State/apply")
    );
    // A generic owner in backticks is read by its name.
    assert_eq!(
        at("rust-analyzer cargo kbl-core 0.5.0 work_fold/impl#[`State<B, C>`]apply().").as_deref(),
        Some("core/work-fold/State/apply")
    );
    // Two of a name: the owner picks one.
    assert_eq!(
        at("State::apply").as_deref(),
        Some("core/work-fold/State/apply")
    );
    // With no owner to pick, the place that holds both.
    assert_eq!(at("apply").as_deref(), Some("core"));
    assert_eq!(at("nowhere"), None);
    assert_eq!(at(""), None);
}

#[test]
fn items_are_placed_where_their_files_and_code_land() {
    let a = arch();
    let places = a.place(&[
        work("b", &["./", "core/src/graph.rs", "core/src/graph.rs"], &[]),
        work("a", &["core/src/work_fold.rs"], &["State::work_map"]),
        work("c", &[], &[]),
        work("d", &["docs/x.md"], &["missing"]),
    ]);
    type Row<'a> = (&'a str, By, Vec<&'a str>);
    let spots: Vec<(&str, Vec<Row>)> = places
        .placed
        .iter()
        .map(|p| {
            (
                p.item.as_str(),
                p.spots
                    .iter()
                    .map(|s| {
                        (
                            s.element.as_str(),
                            s.by,
                            s.from.iter().map(String::as_str).collect(),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        spots,
        vec![
            (
                "a",
                vec![
                    // The method is inside the file's component, so the
                    // component says less and is dropped.
                    (
                        "core/work-fold/State/work_map",
                        By::Code,
                        vec!["State::work_map"]
                    ),
                ]
            ),
            // `./` holds the graph, so only the graph is kept.
            (
                "b",
                vec![("core/graph", By::Files, vec!["core/src/graph.rs"])]
            ),
        ]
    );
    let unplaced: Vec<(&str, Why, Vec<&str>)> = places
        .unplaced
        .iter()
        .map(|u| {
            (
                u.item.as_str(),
                u.why,
                u.from.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        unplaced,
        vec![
            ("c", Why::Undeclared, vec![]),
            ("d", Why::Outside, vec!["docs/x.md", "missing"]),
        ]
    );
    assert_eq!(places.omitted, 0);
}

#[test]
fn past_the_cap_items_are_counted() {
    let a = arch();
    let many: Vec<Work> = (0..MAX_PLACED_ITEMS + 3)
        .map(|i| work(&format!("i{i:04}"), &["core/src/graph.rs"], &[]))
        .collect();
    let places = a.place(&many);
    assert_eq!(places.placed.len(), MAX_PLACED_ITEMS);
    assert_eq!(places.omitted, 3);
}

/// A log and the inline text of each context record in it.
#[derive(Default)]
struct Log {
    records: Vec<(u64, WorkLogged)>,
    texts: BTreeMap<u64, String>,
}

impl Log {
    fn push(&mut self, by: &str, actor: Actor, record: WorkRecord) {
        let offset = self.records.len() as u64;
        if let WorkRecord::Context {
            text: Content::Text(t),
            ..
        } = &record
        {
            self.texts.insert(offset, t.clone());
        }
        let logged = WorkLogged::new(offset, Key::new(by).unwrap(), actor, record);
        self.records.push((offset, logged));
    }
    fn root_in(&mut self, item: &str, repo: &str) {
        self.push(
            "tracker",
            Actor::Tracker,
            WorkRecord::Imported {
                item: id(item),
                source: "github".into(),
                upstream_id: format!("{repo}#{item}"),
                title: format!("Title {item}"),
                labels: vec![],
                milestone: None,
                outside: false,
            },
        );
        self.push(
            "gabriel",
            Actor::Person,
            WorkRecord::Accepted {
                item: id(item),
                tier: Some(1),
                triage_skipped: None,
                admitted_by: None,
            },
        );
    }
    fn files(&mut self, item: &str, text: &str) {
        self.push(
            "gabriel",
            Actor::Person,
            WorkRecord::Context {
                item: id(item),
                entry: Key::new(FILES_ENTRY).unwrap(),
                text: Content::Text(text.into()),
            },
        );
    }
}

#[test]
fn the_work_of_a_repo_is_its_open_items_and_their_files() {
    let mut log = Log::default();
    log.root_in("1", "GetFelix/KBL");
    log.files(
        "1",
        "core/src/graph.rs\n# a comment\n./core/src/overlap.rs\n",
    );
    log.root_in("2", "GetFelix/KBL");
    log.root_in("3", "GetFelix/felix");
    log.files("3", "src/lib.rs\n");
    let state = fold(&log.records);
    let work = state.architecture_work("GetFelix/KBL", |o| log.texts.get(&o).map(String::as_str));
    assert_eq!(
        work,
        vec![
            Work {
                item: id("1"),
                title: "Title 1".into(),
                stage: state.stage(&id("1")),
                files: vec!["core/src/graph.rs".into(), "core/src/overlap.rs".into()],
                code: vec![],
            },
            Work {
                item: id("2"),
                title: "Title 2".into(),
                stage: state.stage(&id("2")),
                files: vec![],
                code: vec![],
            },
        ]
    );
}
