//! The slice an agent is given: on a small tree with a busy part, and on
//! this repo's own `architecture/` for every path it names.

use super::*;
use crate::architecture::parse;
use crate::names::ItemId;

fn work(files: &[&str]) -> Work {
    Work {
        item: ItemId::new("r1".to_owned()).unwrap(),
        title: "fix".into(),
        stage: None,
        files: files.iter().map(|f| (*f).to_owned()).collect(),
        code: Vec::new(),
    }
}

/// A hub component with a declared type and `n` users beside it.
fn busy(n: usize) -> Architecture {
    let mut y = String::from(
        "format: kbl-architecture/1\nname: Demo\nelements:\n  - kind: container\n    id: lib\n    name: lib\n    path: lib/\n    about: The library.\n    elements:\n      - kind: component\n        id: hub\n        name: Hub\n        path: lib/hub.rs\n        about: Where everything meets.\n        elements:\n          - kind: type\n            name: Hub\n            signature: \"pub struct Hub\"\n",
    );
    for i in 0..n {
        y.push_str(&format!(
            "      - kind: component\n        id: p{i}\n        name: Part {i}\n        path: lib/p{i}.rs\n        uses:\n          - to: lib/hub\n            about: calls in\n"
        ));
    }
    let (arch, problems) = parse(&[("demo.yaml".into(), y)]);
    assert!(problems.is_empty(), "{problems:?}");
    arch
}

#[test]
fn a_spot_comes_with_its_parent_its_declared_parts_and_its_neighbours() {
    let arch = busy(3);
    let s = arch.slice(&work(&["lib/hub.rs"]));
    assert_eq!(s.spots.len(), 1);
    assert_eq!(s.spots[0].element, "lib/hub");
    let roles: Vec<(&str, Role)> = s.elements.iter().map(|e| (e.id.as_str(), e.role)).collect();
    assert_eq!(
        roles,
        [
            ("lib/hub", Role::Spot),
            ("lib", Role::Parent),
            ("lib/hub/Hub", Role::Child),
            ("lib/p0", Role::Neighbour),
            ("lib/p1", Role::Neighbour),
            ("lib/p2", Role::Neighbour),
        ]
    );
    let hub = &s.elements[0];
    assert_eq!(hub.about.as_deref(), Some("Where everything meets."));
    assert_eq!(hub.trail, ["", "lib"]);
    assert_eq!(hub.used_by.len(), 3);
    assert_eq!(hub.used_by[0].about.as_deref(), Some("calls in"));
    assert_eq!(s.elements[2].signature.as_deref(), Some("pub struct Hub"));
    // A neighbour carries what it is, not its path or links.
    assert!(s.elements[3].path.is_none() && s.elements[3].uses.is_empty());
    assert_eq!(s.cut, Cut::default());
    assert_eq!(s.spot_names(), [("lib/hub", "Hub")]);
}

#[test]
fn a_busy_part_is_cut_furthest_first_and_the_cut_is_counted() {
    let arch = busy(100);
    let s = arch.slice(&work(&["lib/hub.rs"]));
    assert!(s.elements.len() <= MAX_SLICE_ELEMENTS);
    // Nearest first: never a closer role after a further one.
    assert!(s.elements.windows(2).all(|w| w[0].role <= w[1].role));
    assert_eq!(s.elements[0].role, Role::Spot);
    // 100 neighbours, plus the spot, parent and child: 103 in all.
    assert_eq!(s.elements.len() + s.cut.elements, 103);
    let links: usize = s
        .elements
        .iter()
        .map(|e| e.uses.len() + e.used_by.len() + e.lifted.len())
        .sum();
    assert!(links <= MAX_SLICE_LINKS);
    assert!(s.cut.links >= 100 - MAX_SLICE_LINKS);
    assert!(serde_json::to_vec(&s).unwrap().len() <= MAX_SLICE_BYTES);
}

#[test]
fn long_text_is_clipped_at_a_character() {
    let long = "é".repeat(400);
    let y = format!(
        "format: kbl-architecture/1\nname: Demo\nelements:\n  - kind: container\n    id: lib\n    name: lib\n    path: lib/\n    about: \"{long}\"\n"
    );
    let (arch, _) = parse(&[("demo.yaml".into(), y)]);
    let s = arch.slice(&work(&["lib/a.rs"]));
    let about = s.elements[0].about.as_deref().unwrap();
    assert!(about.len() <= MAX_SLICE_ABOUT && about.ends_with('…'));
}

#[test]
fn an_item_that_lands_nowhere_says_why() {
    let arch = busy(1);
    let none = arch.slice(&work(&[]));
    assert_eq!(none.unplaced.as_ref().map(|u| u.why), Some(Why::Undeclared));
    assert!(none.elements.is_empty());
    let outside = arch.slice(&work(&["docs/readme.md"]));
    let u = outside.unplaced.unwrap();
    assert_eq!(u.why, Why::Outside);
    assert_eq!(u.from, ["docs/readme.md"]);
}

#[test]
fn every_slice_of_this_repo_fits_the_budget() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../architecture");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "yaml") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            files.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
    let (arch, problems) = parse(&files);
    assert!(problems.is_empty(), "{problems:?}");
    let s = arch.slice(&work(&["core/src/work_fold.rs"]));
    let spot = &s.elements[0];
    assert_eq!(
        (spot.id.as_str(), spot.role),
        ("core/work-fold", Role::Spot)
    );
    assert!(spot.about.is_some());
    assert!(
        !spot.used_by.is_empty() && !spot.lifted.is_empty(),
        "{spot:?}"
    );
    assert!(
        s.elements
            .iter()
            .any(|e| e.id == "core" && e.role == Role::Parent)
    );
    // A file no part names sits in the innermost part that holds it.
    let s = arch.slice(&work(&["core/src/work_fold/lanes.rs"]));
    assert_eq!(s.spots[0].element, "core");
    for e in &arch.elements {
        let Some(path) = &e.path else { continue };
        let s = arch.slice(&work(&[path]));
        let bytes = serde_json::to_vec(&s).unwrap().len();
        assert!(bytes <= MAX_SLICE_BYTES, "{path}: {bytes} bytes");
    }
}
