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
    let (arch, problems) = check_repo(&root, None).unwrap();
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
    let (arch, problems) = check_repo(&root, None).unwrap();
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
    let (arch, problems) = check_repo(&root, None).unwrap();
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

const RULED: &str = "format: kbl-architecture/1
name: Shop
rules:
  - deny: lib
    uses: app
    about: the library never calls the app.
elements:
  - kind: container
    id: lib
    name: lib
    path: lib/
  - kind: container
    id: app
    name: app
    path: app/
    uses: [lib]
";

fn git(root: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn a_forbidden_use_fails_the_check_even_when_the_change_drops_the_rule() {
    let root = temp_repo(
        "rules",
        &[
            ("architecture/shop.yaml", RULED),
            ("lib/lib.rs", "pub fn f() {}\n"),
            ("app/main.rs", "fn main() {}\n"),
        ],
    );
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "base"]);
    git(&root, &["tag", "base"]);
    // The change adds the forbidden link and deletes the rule with it.
    let changed = RULED
        .replace(
            "rules:\n  - deny: lib\n    uses: app\n    about: the library never calls the app.\n",
            "",
        )
        .replace("    path: lib/\n", "    path: lib/\n    uses: [app]\n");
    std::fs::write(root.join("architecture/shop.yaml"), &changed).unwrap();
    // Its own files say nothing is wrong.
    let (_, own) = check_repo(&root, None).unwrap();
    assert_eq!(own, vec![]);
    // Held to the base's rules, the link fails.
    let (_, held) = check_repo(&root, Some("base")).unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(
        line(&held[0]),
        "architecture/shop.yaml: `lib` uses `app`, which a rule forbids: the library never calls the app."
    );
    // A ref that is not one is refused before git runs.
    assert!(check_repo(&root, Some("--upload-pack=x")).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn strict_calls_fail_on_an_unlinked_call_or_an_undescribed_file_and_pass_once_both_are_written() {
    use kbl_core::callgraph::{CallGraph, Node};
    let node = |symbol: &str, file: &str| Node {
        symbol: symbol.into(),
        file: file.into(),
        line: 1,
    };
    let graph = CallGraph::new(
        "c".repeat(40),
        vec![
            node("rust-analyzer cargo a run().", "lib/a/run.rs"),
            node("rust-analyzer cargo b put().", "lib/b/put.rs"),
            node("rust-analyzer cargo c util().", "lib/c/util.rs"),
        ],
        vec![(0, 1)],
    )
    .unwrap();
    // Components sit in a container; the container alone describes no file.
    let parts = |uses: &str, c: &str| {
        format!(
            "format: kbl-architecture/1\nname: Demo\nelements:\n  - kind: container\n    id: lib\n    name: lib\n    path: lib/\n    elements:\n      - kind: component\n        name: a\n        path: lib/a/\n{uses}      - kind: component\n        name: b\n        path: lib/b/\n{c}"
        )
    };
    let c = "      - kind: component\n        name: c\n        path: lib/c/\n";
    let uses = "        uses:\n          - to: lib/b\n";
    let calls = |root: &Path, strict: bool| {
        run_calls(CallsArgs {
            root: root.to_path_buf(),
            index: Some(root.join("index.json")),
            scip: None,
            json: true,
            strict,
        })
    };
    let cases = [
        (
            "unlinked",
            parts("", c),
            Some("1 links and 0 files to add to architecture/"),
        ),
        (
            "undescribed",
            parts(uses, ""),
            Some("0 links and 1 files to add to architecture/"),
        ),
        (
            "both",
            parts("", ""),
            Some("1 links and 1 files to add to architecture/"),
        ),
        ("agree", parts(uses, c), None),
    ];
    for (name, yaml, fails) in cases {
        let root = temp_repo(
            &format!("calls-{name}"),
            &[("architecture/system.yaml", &yaml)],
        );
        std::fs::write(root.join("index.json"), graph.to_json()).unwrap();
        // Without --strict the report is printed and the run passes either way.
        calls(&root, false).unwrap();
        match (calls(&root, true), fails) {
            (Ok(()), None) => {}
            (Err(e), Some(said)) => assert_eq!(e.to_string(), said, "{name}"),
            (got, want) => panic!("{name}: got {got:?}, want {want:?}"),
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
