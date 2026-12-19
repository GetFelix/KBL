use super::super::parse;
use super::*;

fn tree(yaml: &str) -> Architecture {
    let (t, problems) = parse(&[("kbl.yaml".into(), yaml.into())]);
    assert!(problems.is_empty(), "{problems:?}");
    t
}

/// `app` with components `ui` and `net`, and `tracker` with `http`. `extra`
/// goes under `ui`'s `draw` function's `uses`, and `more` after `ui`.
fn yaml(draw_uses: &str, more: &str) -> String {
    format!(
        r#"format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: app
    name: app
    path: app/
    elements:
      - kind: component
        id: ui
        name: UI
        path: app/src/ui.rs
        elements:
          - kind: function
            name: draw
            signature: "pub fn draw()"
            uses: [{draw_uses}]
          - kind: function
            name: paint
            signature: "pub fn paint()"
{more}      - kind: component
        id: net
        name: Net
        path: app/src/net.rs
        elements:
          - kind: function
            name: fetch
            signature: "pub fn fetch()"
  - kind: container
    id: tracker
    name: tracker
    path: tracker/
    elements:
      - kind: component
        id: http
        name: HTTP
        path: tracker/src/http.rs
        elements:
          - kind: function
            name: serve
            signature: "pub fn serve()"
"#
    )
}

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.into(),
        to: to.into(),
    }
}

#[test]
fn a_link_inside_one_component_lifts_to_nothing() {
    let old = tree(&yaml("", ""));
    let new = tree(&yaml("app/ui/paint", ""));
    let s = structure(&old, &new);
    assert!(s.edges_added.is_empty(), "{s:?}");
    assert!(!s.structural());
}

#[test]
fn a_link_across_components_or_containers_is_named_lifted() {
    let old = tree(&yaml("", ""));
    let new = tree(&yaml("app/net/fetch, tracker/http/serve", ""));
    let s = structure(&old, &new);
    assert_eq!(
        s.edges_added,
        [edge("app/ui", "app/net"), edge("app/ui", "tracker/http")]
    );
    assert!(s.structural());
    assert_eq!(lift(&new, "app/ui/draw").as_deref(), Some("app/ui"));
    assert_eq!(lift(&new, "app").as_deref(), Some("app"));
    assert_eq!(lift(&new, ""), None);
    // The way back removes it, which is shown and not structural.
    let back = structure(&new, &old);
    assert!(back.edges_added.is_empty());
    assert_eq!(back.edges_removed.len(), 2);
    assert!(!back.structural());
}

#[test]
fn a_new_component_is_a_part_and_an_edit_is_an_element() {
    let old = tree(&yaml("", ""));
    let more = r#"      - kind: component
        id: theme
        name: Theme
        path: app/src/theme.rs
"#;
    let new = tree(&yaml("", more));
    let s = structure(&old, &new);
    assert_eq!(s.parts, ["app/theme"]);
    assert!(s.structural());
    let edited = tree(&yaml("", "").replace("name: Net", "name: Network"));
    let s = structure(&old, &edited);
    assert_eq!(s.elements, ["app/net"]);
    assert!(s.parts.is_empty() && !s.structural());
    assert!(structure(&old, &old) == Structure::default());
}
