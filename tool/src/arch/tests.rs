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
