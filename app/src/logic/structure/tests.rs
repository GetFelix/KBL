use super::*;
use crate::logic::arch::{Crumb, Part};
use crate::model::ItemRow;

fn link(from: &str, to: &str) -> Link {
    Link {
        from: from.into(),
        to: to.into(),
    }
}

fn added(from: &str, to: &str, covered: bool, ruling: Option<u32>) -> AddedLink {
    AddedLink {
        from: from.into(),
        to: to.into(),
        covered,
        ruling,
    }
}

fn part(id: &str, side: Side) -> Part {
    Part {
        id: id.into(),
        kind: "container".into(),
        name: id.into(),
        about: None,
        path: None,
        signature: None,
        inside: 0,
        side,
        col: 0,
        state: None,
        violations: 0,
        rules: vec![],
    }
}

fn level(parts: Vec<Part>) -> Level {
    Level {
        at: Crumb {
            id: String::new(),
            name: "KBL".into(),
            kind: "system".into(),
        },
        about: None,
        path: None,
        signature: None,
        trail: vec![],
        parts,
        links: vec![],
        uses: vec![],
        used_by: vec![],
        omitted: 0,
        rules: vec![],
    }
}

fn row(id: &str, stage: &str, s: StructureRow) -> ItemRow {
    ItemRow {
        id: id.into(),
        title: format!("Item {id}"),
        stage: stage.into(),
        repo: Some("GetFelix/kbl".into()),
        structure: Some(s),
        ..ItemRow::default()
    }
}

#[test]
fn the_row_reads_the_folds_view() {
    let v: StructureRow = serde_json::from_value(serde_json::json!({
        "head": "abc",
        "unknown": false,
        "edges": [
            {"from": "app/ui", "to": "tracker/http", "covered": true, "ruling": 2},
            {"from": "app/ui", "to": "core/fold", "covered": false}
        ],
        "parts": ["app/theme"],
        "elements": 3
    }))
    .unwrap();
    assert_eq!(v.uncovered().count(), 1);
    assert_eq!(cover_text(&v.edges[0]), "Covered by ruling D2");
    assert_eq!(cover_text(&v.edges[1]), "Needs a person");
    assert_eq!(
        cover_text(&added("a", "b", true, None)),
        "Approved on this item"
    );
    assert_eq!(
        summary(&v),
        "It adds 2 links between components; 1 still need a person. \
         It adds, removes or moves 1 component or container."
    );
    assert_eq!(
        link_text("app/ui", "core/fold"),
        "app/ui \u{2192} core/fold"
    );
}

#[test]
fn the_summary_says_when_nothing_is_known_or_nothing_is_structural() {
    let unknown = StructureRow {
        unknown: true,
        ..StructureRow::default()
    };
    assert!(summary(&unknown).contains("not read yet"));
    let quiet = StructureRow {
        edges_removed: vec![link("app", "core")],
        ..StructureRow::default()
    };
    assert_eq!(summary(&quiet), "It removes 1 link, which needs no ruling.");
    assert_eq!(
        summary(&StructureRow::default()),
        "Its architecture changes stay inside components."
    );
}

#[test]
fn an_approval_needs_links_and_a_reason_within_bounds() {
    let one = [link("app/ui", "tracker/http")];
    assert_eq!(
        approve_problem(&[], "x"),
        Some("Tick the links to approve.")
    );
    assert_eq!(
        approve_problem(&one, "  "),
        Some("Say why these links should exist.")
    );
    let many: Vec<Link> = (0..=MAX_EDGES)
        .map(|i| link(&format!("a{i}"), "b"))
        .collect();
    assert!(approve_problem(&many, "x").is_some());
    assert!(approve_problem(&one, &"x".repeat(MAX_WHY + 1)).is_some());
    assert_eq!(approve_problem(&one, "the app reads its routes"), None);
    let r = approve_request("r1", &one, " the app reads its routes ");
    assert_eq!(r.path, "/v1/work/structure");
    assert_eq!(
        r.body,
        serde_json::json!({
            "item": "r1",
            "edges": [{"from": "app/ui", "to": "tracker/http"}],
            "why": "the app reads its routes",
        })
    );
}

#[test]
fn a_ruling_names_the_links_and_takes_the_reason_as_its_text() {
    let one = [link("app/ui", "tracker/http")];
    let r = ruling_request("f1", 7, &one, "the app reads its routes");
    assert_eq!(r.path, "/v1/work/features/rulings/commit");
    assert_eq!(r.body["title"], "app/ui may use tracker/http");
    assert_eq!(r.body["text"], "the app reads its routes");
    assert_eq!(r.body["expected_version"], 7);
    assert_eq!(
        r.body["edges"],
        serde_json::json!([{"from": "app/ui", "to": "tracker/http"}])
    );
    let two = [link("a", "b"), link("a", "c")];
    assert_eq!(ruling_title(&two), "Allow 2 new links between components");
    let long = [link(&"x".repeat(100), &"y".repeat(100))];
    assert!(ruling_title(&long).len() <= 120);
}

#[test]
fn waiting_links_are_the_uncovered_ones_of_open_roots_in_the_repo() {
    let s = StructureRow {
        edges: vec![
            added("app/ui", "tracker/http", false, None),
            added("app/ui", "core", true, Some(1)),
        ],
        ..StructureRow::default()
    };
    let mut other = row("r3", "in_review", s.clone());
    other.repo = Some("GetFelix/felix".into());
    let rows = [
        row("r1", "in_review", s.clone()),
        row("r2", "closed", s),
        other,
    ];
    let w = waiting_in(&rows, "GetFelix/kbl");
    assert_eq!(w.len(), 1);
    assert_eq!(
        (w[0].item.as_str(), &w[0].link),
        ("r1", &link("app/ui", "tracker/http"))
    );
}

#[test]
fn a_waiting_link_is_drawn_between_the_boxes_that_hold_its_ends() {
    let top = level(vec![
        part("app", Side::In),
        part("tracker", Side::In),
        part("core", Side::In),
    ]);
    let w = |from: &str, to: &str, item: &str| Waiting {
        link: link(from, to),
        item: item.into(),
        title: format!("Item {item}"),
    };
    let ws = [
        w("app/ui", "tracker/http", "r1"),
        w("app/net", "tracker/http", "r2"),
        // Inside one box: nothing to draw at this level.
        w("app/ui", "app/net", "r3"),
        // An end no box holds.
        w("app/ui", "mcp/server", "r4"),
    ];
    let drawn = drawn_waiting(&top, &ws);
    assert_eq!(drawn.len(), 1);
    let (l, under) = &drawn[0];
    assert_eq!(
        (l.from.as_str(), l.to.as_str(), l.count, l.pending),
        ("app", "tracker", 2, true)
    );
    assert_eq!(under.len(), 2);
    assert!(waiting_title(under).starts_with("Needs a ruling:\napp/ui \u{2192} tracker/http"));
    // Down in `app`, the end outside reaches a side box when the level shows one.
    let mut inside = level(vec![
        part("app/ui", Side::In),
        part("app/net", Side::In),
        part("tracker/http", Side::Used),
    ]);
    inside.at.id = "app".into();
    let drawn = drawn_waiting(&inside, &ws);
    let pairs: Vec<(&str, &str)> = drawn
        .iter()
        .map(|(l, _)| (l.from.as_str(), l.to.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("app/ui", "tracker/http"),
            ("app/net", "tracker/http"),
            ("app/ui", "app/net")
        ]
    );
}
