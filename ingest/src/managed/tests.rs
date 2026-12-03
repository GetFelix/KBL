use serde_json::{Value, json};

use super::*;

fn managed(worker: Value) -> Arc<Managed> {
    let mut cfg = json!({
        "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
        "secrets_dir": "/run/secrets",
        "allowed_secrets": ["gh-token"],
    });
    for (k, v) in worker.as_object().unwrap() {
        cfg[k] = v.clone();
    }
    let cfg = Config::parse(&cfg.to_string()).unwrap();
    assert!(cfg.tracker_managed());
    Managed::new(cfg)
}

fn github() -> Arc<Managed> {
    managed(json!({ "github": { "token_env": "G" } }))
}

fn answer(secret: &str, rules: Value) -> Value {
    json!({
        "connection": { "sources": ["github:o/one"], "secret": secret },
        "rules": rules,
    })
}

fn one(repo: &str, labels: &[&str]) -> Value {
    json!([{ "source": format!("github:{repo}"), "rules": [
        { "name": format!("ok@{repo}"), "repo": repo, "labels_all": labels, "mode": "admit" }
    ] }])
}

#[test]
fn a_rule_change_moves_the_generation_and_a_repeat_does_not() {
    let m = github();
    assert_eq!(m.generation(), 0);
    assert!(m.take(&answer("none", one("o/one", &["a"]))).unwrap());
    assert_eq!(m.generation(), 1);
    assert!(!m.take(&answer("none", one("o/one", &["a"]))).unwrap());
    assert_eq!(m.generation(), 1);
    assert!(m.take(&answer("none", one("o/one", &["b"]))).unwrap());
    let (generation, assigned) = m.current();
    assert_eq!(generation, 2);
    assert_eq!(assigned.rules[0].labels_all, vec!["b".to_owned()]);
    // A paused or removed source leaves the answer, and its rules with it.
    assert!(m.take(&answer("none", json!([]))).unwrap());
    assert!(m.current().1.rules.is_empty());
}

#[test]
fn a_secret_file_must_be_allowed_and_replaces_the_files_credential() {
    let m = github();
    let e = m
        .take(&answer("file:other-team", one("o/one", &["a"])))
        .unwrap_err();
    assert!(
        e.to_string()
            .contains("not in this worker's allowed_secrets"),
        "{e}"
    );
    assert_eq!(
        m.generation(),
        0,
        "a refused answer keeps the last good one"
    );
    assert!(m.take(&answer("file:../etc", json!([]))).is_err());
    assert!(m.take(&answer("sealed:x", json!([]))).is_err());

    m.take(&answer("file:gh-token", one("o/one", &["a"])))
        .unwrap();
    let (_, assigned) = m.current();
    let cfg = m.config(&assigned);
    let gh = cfg.github.unwrap();
    assert_eq!(
        gh.token_file.as_deref(),
        Some(std::path::Path::new("/run/secrets/gh-token"))
    );
    assert!(gh.token_env.is_none());
    assert_eq!(cfg.rules.len(), 1);
}

#[test]
fn a_source_whose_rules_this_worker_refuses_is_left_out() {
    let m = managed(json!({ "jira": {
        "site": "acme", "api": "https://acme.atlassian.net", "email": "bot@acme.test", "token_env": "J"
    } }));
    let rules = json!([
        { "source": "jira:acme/OK", "rules": [
            { "name": "ok@acme/OK", "repo": "acme/OK", "jql": "project = OK", "mode": "admit" }
        ] },
        // Another site's project: the core checks pass, this worker's do not.
        { "source": "jira:other/NO", "rules": [
            { "name": "no@other/NO", "repo": "other/NO", "jql": "project = NO", "mode": "admit" }
        ] },
    ]);
    assert!(m.take(&answer("none", rules)).unwrap());
    let (_, assigned) = m.current();
    let names: Vec<&str> = assigned.rules.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["ok@acme/OK"]);
}

#[test]
fn a_file_with_rules_is_file_managed_and_a_file_without_needs_a_group() {
    let rule = json!({ "name": "r", "repo": "o/r", "labels_all": ["a"], "mode": "admit" });
    let with_rules = Config::parse(
        &json!({
            "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
            "github": { "token_env": "G" },
            "rules": [rule],
        })
        .to_string(),
    )
    .unwrap();
    assert!(!with_rules.tracker_managed());
    let e = Config::parse(
        &json!({
            "tracker": { "url": "http://t", "token_env": "T" },
            "github": { "token_env": "G" },
        })
        .to_string(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("tracker.group"), "{e}");
    let e = Config::parse(
        &json!({
            "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
            "github": { "token_env": "G" },
            "allowed_secrets": ["a"],
        })
        .to_string(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("secrets_dir"), "{e}");
}
