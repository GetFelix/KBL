//! A fixture repo whose fix is one file and whose tests are shell scripts.

use super::*;

/// A repo with a bug on its first commit, and a fix with tests on its second.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("kbl-revert-fixture-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = Fixture(dir);
        f.git(&["init", "--quiet"]);
        f.write("answer.txt", "41\n");
        f.write(
            CONFIG,
            "command = \"sh tests/{test}.sh\"\npassed_output = \"ran {test}\"\n",
        );
        f.commit("the bug");
        f.write("answer.txt", "42\n");
        f.write("helper.sh", "answer() { cat answer.txt; }\n");
        // Fails without the fix.
        f.write(
            "tests/guards.sh",
            "echo ran guards; test \"$(cat answer.txt)\" = 42\n",
        );
        // Has nothing to do with the fix.
        f.write("tests/unrelated.sh", "echo ran unrelated\n");
        // Cannot even load without the file the fix adds.
        f.write(
            "tests/needs_helper.sh",
            ". ./helper.sh; echo ran needs_helper; test \"$(answer)\" = 42\n",
        );
        // Fails without the fix, but never says it ran.
        f.write("tests/silent.sh", "test \"$(cat answer.txt)\" = 42\n");
        f.commit(
            "the fix\n\nKbl-Revert-Test: guards\nKbl-Revert-Test: --help\nKbl-Revert-Test: unrelated",
        );
        f
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.0, args).unwrap()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            message,
        ]);
    }

    fn check(&self, test: &str) -> Outcome {
        let base = commit(&self.0, "HEAD~1").unwrap();
        let head = commit(&self.0, "HEAD").unwrap();
        let mut config = read_config(&self.0, &base).unwrap();
        config.tests = DEFAULT_GLOBS.map(str::to_owned).to_vec();
        check(&self.0, &base, &head, &config, test).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_a_test_that_depends_on_the_change_passes() {
    let f = Fixture::new("verdicts");
    assert!(f.check("guards").passed());
    let unrelated = f.check("unrelated");
    assert!(unrelated.reverted.is_none() && unrelated.head_passed);
    assert!(!unrelated.passed());
    // It does not load with the fix reverted, which counts as failing.
    assert!(f.check("needs_helper").passed());
    let silent = f.check("silent");
    assert!(silent.head_passed && !silent.head_ran && !silent.passed());
    // The caller's own tree is as it was.
    assert_eq!(f.git(&["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(f.0.join("answer.txt")).unwrap(),
        "42\n"
    );
}

#[test]
fn the_commits_name_the_tests() {
    let f = Fixture::new("trailers");
    let base = commit(&f.0, "HEAD~1").unwrap();
    assert_eq!(
        named_tests(&f.0, &base, "HEAD").unwrap(),
        ["guards", "unrelated"]
    );
}

#[test]
fn the_config_is_the_merge_bases() {
    let f = Fixture::new("config");
    f.write(CONFIG, "command = \"true {test}\"\n");
    f.commit("loosen the check");
    let base = commit(&f.0, "HEAD~2").unwrap();
    let config = read_config(&f.0, &base).unwrap();
    assert_eq!(config.command.as_deref(), Some("sh tests/{test}.sh"));
}

#[test]
fn a_name_is_not_found_inside_another() {
    assert!(shows("test a::reads ... ok", "reads ... ok"));
    assert!(shows("reads ... ok", "reads ... ok"));
    assert!(!shows("test spreads ... ok", "reads ... ok"));
}

#[test]
fn a_name_reaches_the_runner_as_one_argument() {
    assert_eq!(
        argv("pytest -k {test}", "a b; rm").unwrap(),
        ["pytest", "-k", "a b; rm"]
    );
    assert!(argv("cargo test", "t").is_err());
    assert!(!usable("-x") && !usable("a$B") && !usable(&"t".repeat(MAX_CHECK_NAME)));
    let child = gitlab_child(&["a: \"b\"".into()], "base", "head");
    let value: serde_json::Value = serde_json::from_str(&child).unwrap();
    assert_eq!(
        value["kbl-revert: a: \"b\""]["variables"]["KBL_REVERT_TEST"],
        "a: \"b\""
    );
}
