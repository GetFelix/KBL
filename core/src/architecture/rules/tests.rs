use super::super::{Architecture, ElementState, Found, Problem, check, parse};
use super::*;

fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
        .collect()
}

const TARGET: &str = r#"
format: kbl-architecture/1
name: KBL
rules:
  - deny: core
    uses: [tracker, ingest/**]
    about: core is a library; services depend on it, never the reverse.
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    elements:
      - kind: component
        id: fold
        name: Fold
        path: core/src/fold.rs
        uses:
          - to: core/graph
          - to: queue
            state: planned
      - kind: component
        id: graph
        name: Graph
        path: core/src/graph.rs
  - kind: container
    id: tracker
    name: kbl-tracker
    path: tracker/
    state: retiring
    uses: [core]
  - kind: container
    id: ingest
    name: kbl-ingest
    path: ingest/
  - kind: container
    id: queue
    name: Work queue
    state: planned
    elements:
      - kind: component
        id: api
        name: API
        elements:
          - kind: interface
            name: Queue
"#;

fn target() -> (Architecture, Vec<Problem>) {
    parse(&files(&[("kbl.yaml", TARGET)]))
}

#[test]
fn states_planned_uses_and_rules_parse() {
    let (a, problems) = target();
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(a.get("queue").unwrap().state, Some(ElementState::Planned));
    // What sits in a planned part is planned, and needs no path.
    assert_eq!(
        a.get("queue/api").unwrap().state,
        Some(ElementState::Planned)
    );
    assert_eq!(
        a.get("queue/api/Queue").unwrap().state,
        Some(ElementState::Planned)
    );
    assert_eq!(
        a.get("tracker").unwrap().state,
        Some(ElementState::Retiring)
    );
    let links: Vec<(&str, &str, bool)> = a
        .relations
        .iter()
        .map(|r| (r.from.as_str(), r.to.as_str(), r.planned))
        .collect();
    assert!(links.contains(&("core/fold", "queue", true)));
    assert!(links.contains(&("core/fold", "core/graph", false)));
    assert_eq!(a.rules.len(), 1);
    assert_eq!(a.rules[0].deny, ["core"]);
    assert_eq!(a.rules[0].uses, ["tracker", "ingest/**"]);
    assert_eq!(a.rules[0].file, "kbl.yaml");
    // Nothing on disk is looked up for a planned part.
    let mut looked = Vec::new();
    let mut look = |p: &str| {
        looked.push(p.to_owned());
        Found::Dir
    };
    let _ = check(&a, &mut look);
    assert!(looked.iter().all(|p| !p.contains("queue")), "{looked:?}");
}

#[test]
fn a_state_where_it_does_not_belong_or_a_bad_rule_is_a_problem() {
    let bad = r#"
format: kbl-architecture/1
name: KBL
rules:
  - deny: core
    uses: nowhere
  - deny: core
  - deny: "core/../x"
    uses: core
  - deny: core
    uses: core
    when: always
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    state: someday
    elements:
      - kind: component
        id: c
        name: C
        path: core/c.rs
        elements:
          - kind: function
            name: f
            state: planned
  - kind: container
    id: plan
    name: Plan
    state: planned
    uses:
      - to: core
        state: maybe
    elements:
      - kind: component
        id: built
        name: Built
        state: retiring
"#;
    let (_, problems) = parse(&files(&[("kbl.yaml", bad)]));
    let text: Vec<String> = problems
        .iter()
        .map(|p| format!("{}: {}", p.element.clone().unwrap_or_default(), p.message))
        .collect();
    let has = |s: &str| text.iter().any(|t| t.contains(s));
    assert!(
        has("core: has a `state` that is not `planned` or `retiring`"),
        "{text:?}"
    );
    assert!(
        has("core/c/f: has a `state`, which only containers"),
        "{text:?}"
    );
    assert!(
        has("plan/built: is retiring, but sits in a planned part"),
        "{text:?}"
    );
    assert!(has("whose `state` is not `planned`"), "{text:?}");
    assert!(
        has("has a rule pattern `nowhere` that matches no element"),
        "{text:?}"
    );
    assert!(has("needs `deny` and `uses`"), "{text:?}");
    assert!(has("has pattern `core/../x`"), "{text:?}");
    assert!(has("has a rule with an unknown key `when`"), "{text:?}");
}

#[test]
fn rules_are_bounded() {
    let many: String = (0..=MAX_RULES)
        .map(|_| "  - deny: core\n    uses: core\n")
        .collect();
    let text = format!(
        "format: kbl-architecture/1\nname: KBL\nrules:\n{many}elements:\n  - kind: container\n    id: core\n    name: core\n"
    );
    let (a, problems) = parse(&files(&[("kbl.yaml", &text)]));
    assert_eq!(a.rules.len(), MAX_RULES);
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("more than 200 rules"))
    );
    let wide: Vec<String> = (0..=MAX_RULE_PATTERNS).map(|i| format!("c{i}")).collect();
    let text = format!(
        "format: kbl-architecture/1\nname: KBL\nrules:\n  - deny: core\n    uses: [{}]\n",
        wide.join(", ")
    );
    let (a, problems) = parse(&files(&[("kbl.yaml", &text)]));
    assert!(a.rules.is_empty());
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("over 20 on a side"))
    );
    let long = "x".repeat(MAX_PATTERN_BYTES + 1);
    assert!(pattern_problem(&long).is_some());
}

#[test]
fn a_link_breaks_a_rule_from_anywhere_inside_the_parts_it_names() {
    let (a, _) = target();
    // A method deep in `core` using something deep in `ingest`.
    let v = a.violations([("core/fold/apply", "ingest/github/poll")]);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].rule, 0);
    // `tracker` is named bare: it and what is inside it.
    assert_eq!(a.violations([("core", "tracker/http")]).len(), 1);
    // The other way is fine, and so is core using itself.
    assert!(a.violations([("tracker", "core")]).is_empty());
    assert!(a.violations([("core/fold", "core/graph")]).is_empty());
    assert!(a.declared_violations().is_empty());
    assert_eq!(a.rule_text(0), "core must not use tracker, ingest/**");
}

#[test]
fn a_star_is_one_segment_and_a_double_star_any() {
    assert!(pattern_matches("core/*", "core/fold"));
    assert!(!pattern_matches("core/*", "core/fold/apply"));
    assert!(pattern_matches("core/**", "core/fold/apply"));
    assert!(pattern_matches("core/**", "core"));
    assert!(!pattern_matches("core/**", "corelib"));
    assert!(applies("core/*", "core/fold/apply"));
    assert!(!applies("core/*", "core"));
}

#[test]
fn a_declared_use_a_rule_forbids_is_found() {
    let text = TARGET.replace(
        "        path: core/src/graph.rs\n",
        "        path: core/src/graph.rs\n        uses: [tracker]\n",
    );
    let (a, problems) = parse(&files(&[("kbl.yaml", &text)]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        a.declared_violations(),
        [Violation {
            from: "core/graph".into(),
            to: "tracker".into(),
            rule: 0
        }]
    );
}

#[test]
fn a_tree_stored_before_these_fields_still_reads() {
    let old = r#"{"elements":[{"id":"","kind":"system","name":"KBL"},{"id":"core","kind":"container","name":"core","parent":""}],"relations":[{"from":"core","to":"core2"}]}"#;
    let a: Architecture = serde_json::from_str(old).unwrap();
    assert!(a.rules.is_empty());
    assert_eq!(a.elements[1].state, None);
    assert!(!a.relations[0].planned);
    // And a tree with none of them writes none of them.
    let back = serde_json::to_string(&a).unwrap();
    assert!(!back.contains("state") && !back.contains("planned") && !back.contains("rules"));
}

#[test]
fn a_level_carries_states_planned_links_and_the_rules_they_break() {
    let text = TARGET.replace(
        "        path: core/src/graph.rs\n",
        "        path: core/src/graph.rs\n        elements:\n          - kind: module\n            id: draw\n            name: draw\n            uses: [tracker]\n",
    );
    let (a, problems) = parse(&files(&[("kbl.yaml", &text)]));
    assert!(problems.is_empty(), "{problems:?}");
    // At the top: the violation three levels down shows on `core` and on its link.
    let top = a.level("").unwrap();
    let part = |l: &crate::architecture::Level, id: &str| {
        l.parts.iter().find(|p| p.id == id).cloned().unwrap()
    };
    assert_eq!(part(&top, "core").violations, 1);
    assert_eq!(part(&top, "tracker").violations, 0);
    assert_eq!(part(&top, "queue").state, Some(ElementState::Planned));
    assert_eq!(part(&top, "tracker").state, Some(ElementState::Retiring));
    let link = |l: &crate::architecture::Level, from: &str, to: &str| {
        l.links
            .iter()
            .find(|x| x.from == from && x.to == to)
            .cloned()
            .unwrap()
    };
    assert_eq!(link(&top, "core", "tracker").violates, [0]);
    assert!(link(&top, "core", "queue").planned);
    assert!(!link(&top, "tracker", "core").planned);
    // The rule covers `core`, so it is marked there and not at the top.
    assert!(!top.rules[0].here);
    let core = a.level("core").unwrap();
    assert!(core.rules[0].here);
    assert_eq!(part(&core, "core/graph").violations, 1);
    assert_eq!(part(&core, "core/graph").rules, [0]);
    assert!(part(&top, "tracker").rules.is_empty());
    assert_eq!(part(&core, "core/fold").violations, 0);
    assert_eq!(link(&core, "core/graph", "tracker").violates, [0]);
    // Down where it is declared.
    let graph = a.level("core/graph").unwrap();
    assert_eq!(part(&graph, "core/graph/draw").violations, 1);
}
