//! `arch check` on a small repo written to a temp directory, and on this
//! repo's own `architecture/`, which CI also runs.

use super::*;

fn temp_repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("kbl-arch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    root
}

#[test]
fn the_check_reads_every_file_and_names_what_drifted() {
    let root = temp_repo(
        "drift",
        &[
            (
                "architecture/index.yaml",
                "format: kbl-architecture/1\nname: Demo\nelements:\n  - kind: container\n    id: lib\n    name: lib\n    path: lib/\n",
            ),
            (
                "architecture/lib/parts.yml",
                "format: kbl-architecture/1\nin: lib\nelements:\n  - kind: component\n    name: Parser\n    path: lib/parse.rs\n    elements:\n      - kind: function\n        name: parse\n      - kind: function\n        name: unparse\n",
            ),
            ("architecture/notes.md", "not read"),
            ("lib/parse.rs", "pub fn parse(s: &str) {}\n"),
        ],
    );
    let (arch, problems) = check_repo(&root).unwrap();
    assert_eq!(arch.elements.len(), 5);
    let said: Vec<String> = problems.iter().map(line).collect();
    assert_eq!(
        said,
        [
            "architecture/lib/parts.yml: `lib/Parser/unparse` is a function named `unparse`, which `lib/parse.rs` does not declare"
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn kbls_own_architecture_agrees_with_the_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let (arch, problems) = check_repo(&root).unwrap();
    let said: Vec<String> = problems.iter().map(line).collect();
    assert_eq!(said, Vec::<String>::new());
    assert!(arch.elements.len() > 50, "{}", arch.elements.len());
}

#[test]
fn a_draft_groups_code_by_directory_and_links_the_calls_between_them() {
    use kbl_core::callgraph::{CallGraph, Node};
    let node = |symbol: &str, file: &str| Node {
        symbol: symbol.into(),
        file: file.into(),
        line: 1,
    };
    // Everything is under src/, so the draft groups one level deeper.
    let graph = CallGraph::new(
        "a".repeat(40),
        vec![
            node("rust-analyzer cargo app main().", "src/app/main.rs"),
            node("rust-analyzer cargo app run().", "src/app/run.rs"),
            node("rust-analyzer cargo store Store#put().", "src/store/mod.rs"),
            node("rust-analyzer cargo store Store#get().", "src/store/mod.rs"),
            node("rust-analyzer cargo util \"quoted\"().", "src/util/mod.rs"),
            node("rust-analyzer cargo lib top().", "src/lib.rs"),
        ],
        vec![(0, 1), (1, 2), (1, 3), (0, 3), (2, 4), (5, 0)],
    )
    .unwrap();
    let text = draft("Demo", &graph);
    assert!(text.contains("    id: app\n    name: \"app\"\n    path: \"src/app/\"\n"));
    assert!(text.contains("      - to: store\n        about: \"3 calls, such as run -> put\"\n"));
    assert!(
        text.contains(
            "      - to: util\n        about: \"1 call, such as put -> \\\"quoted\\\"\"\n"
        )
    );
    // src/lib.rs sits above the groups, so its call is left to `arch calls`.
    assert!(!text.contains("lib"), "{text}");

    let root = temp_repo(
        "draft",
        &[
            ("src/app/main.rs", "fn main() {}\n"),
            ("src/store/mod.rs", "pub struct Store;\n"),
            ("src/util/mod.rs", "\n"),
        ],
    );
    std::fs::create_dir_all(root.join("architecture")).unwrap();
    std::fs::write(root.join("architecture/system.yaml"), &text).unwrap();
    let (arch, problems) = check_repo(&root).unwrap();
    let said: Vec<String> = problems.iter().map(line).collect();
    assert_eq!(said, Vec::<String>::new());
    assert_eq!(arch.elements.len(), 4);
    assert_eq!(arch.relations.len(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_draft_keeps_two_directories_whose_names_clean_to_one_id_apart() {
    use kbl_core::callgraph::{CallGraph, Node};
    let node = |symbol: &str, file: &str| Node {
        symbol: symbol.into(),
        file: file.into(),
        line: 1,
    };
    let graph = CallGraph::new(
        "b".repeat(40),
        vec![node("a", "web app/x.rs"), node("b", "web-app/y.rs")],
        vec![(0, 1)],
    )
    .unwrap();
    let text = draft("Two", &graph);
    assert!(text.contains("    id: web-app\n    name: \"web-app\"\n    path: \"web app/\"\n"));
    assert!(text.contains("    id: web-app-2\n"));
    assert!(text.contains("      - to: web-app-2\n"));
    let (_, problems) = kbl_core::architecture::parse(&[("system.yaml".into(), text)]);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn a_draft_goes_into_a_directory_with_no_yaml_and_not_beside_one() {
    let root = temp_repo("draft-dir", &[("src/a.rs", "\n")]);
    assert!(!has_files(&root), "no architecture/ at all");
    let dir = root.join("architecture");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("README.md"), "notes\n").unwrap();
    std::fs::write(dir.join(".gitkeep"), "").unwrap();
    assert!(!has_files(&root), "a README and .gitkeep are not files");
    std::fs::write(dir.join("system.yaml"), "x: 1\n").unwrap();
    assert!(has_files(&root));
    std::fs::remove_dir_all(root).unwrap();
}
