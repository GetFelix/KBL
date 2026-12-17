//! The architecture map's level, read from the tree `kbl-tool arch show`
//! prints for KBL's own `architecture/`.

use kbl_core::architecture;
use serde_json::Value;

fn kbl_tree() -> String {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../architecture");
    let mut files = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "yaml") {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            files.push((name, std::fs::read_to_string(&p).unwrap()));
        }
    }
    let (arch, problems) = architecture::parse(&files);
    assert_eq!(problems, vec![]);
    serde_json::to_string(&arch).unwrap()
}

#[test]
fn the_level_of_kbls_own_architecture_reads_from_its_tree() {
    let tree = kbl_tree();
    let top: Value = serde_json::from_str(&kbl_wasm::architecture_level(&tree, "")).unwrap();
    assert_eq!(top["at"]["name"], "KBL");
    let ids: Vec<&str> = top["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"core") && ids.contains(&"app"), "{ids:?}");
    // The app uses the tracker, which uses the core: left to right.
    let col = |id: &str| {
        top["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["col"]
            .as_u64()
            .unwrap()
    };
    assert!(col("app") < col("tracker") && col("tracker") < col("core"));

    let fold: Value =
        serde_json::from_str(&kbl_wasm::architecture_level(&tree, "core/work-fold")).unwrap();
    assert_eq!(fold["trail"][1]["name"], "kbl-core");
    assert!(
        fold["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "core/graph" && p["side"] == "used")
    );

    let bad: Value = serde_json::from_str(&kbl_wasm::architecture_level("{", "")).unwrap();
    assert_eq!(bad["error"], "bad_tree");
    let gone: Value = serde_json::from_str(&kbl_wasm::architecture_level(&tree, "nope")).unwrap();
    assert_eq!(gone["error"], "not_found");
}
