use serde_json::{Value, json};

use kbl_core::sealed::{Envelope, SecretKey, reseal_proof, seal};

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

#[test]
fn queued_checks_are_taken_once_and_run_with_the_checked_rules() {
    let m = github();
    let mut a = answer("none", json!([]));
    a["checks"] = json!([{ "id": "c1", "source": "github:o/one", "rules": [
        { "name": "p0@o/one", "repo": "o/one", "labels_any": ["p0"], "mode": "admit" }
    ] }]);
    m.take(&a).unwrap();
    // The same check in the next answer is not queued again.
    m.take(&a).unwrap();
    let c = m.next_check().unwrap();
    assert_eq!((c.id.as_str(), c.source.as_str()), ("c1", "github:o/one"));
    assert!(m.next_check().is_none());
    let cfg = m.check_config(&c.rules).unwrap();
    assert_eq!(cfg.rules[0].labels_any, vec!["p0".to_owned()]);
    // Rules the worker's own checks refuse are reported, not run.
    let jira = json!([{ "name": "j", "repo": "o/one", "jql": "x", "mode": "admit" }]);
    assert!(m.check_config(&jira).is_err());
}

fn key(seed: u8) -> SecretKey {
    SecretKey::from_bytes([seed; 32])
}

/// A connection `gh` whose secret was pasted and sealed at `version`.
fn sealed(version: u64, to: &[&SecretKey], secret: &[u8]) -> (Value, Envelope) {
    let mut n = 0u8;
    let mut fill = |b: &mut [u8]| {
        for x in b.iter_mut() {
            n = n.wrapping_add(7);
            *x = n;
        }
    };
    let to: Vec<_> = to.iter().map(|k| k.public()).collect();
    let envelope = kbl_core::sealed::seal("t1", "gh", version, &to, secret, &mut fill).unwrap();
    let answer = json!({
        "connection": {
            "name": "gh", "sources": ["github:o/one"],
            "secret": "sealed:gh", "secret_version": version,
        },
        "rules": one("o/one", &["a"]),
    });
    (answer, envelope)
}

fn bare(k: Option<SecretKey>) -> Arc<Managed> {
    let cfg = json!({
        "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
        "github": {},
    });
    Managed::with_key(Config::parse(&cfg.to_string()).unwrap(), k)
}

#[test]
fn a_worker_with_no_credential_waits_for_one_and_says_why() {
    let m = bare(None);
    assert_eq!(
        Managed::sealed_wanted(&answer("none", json!([]))),
        None,
        "nothing to fetch for a plain reference"
    );
    m.take(&answer("none", one("o/one", &["a"]))).unwrap();
    assert_eq!(m.current().1.problem, Some(Problem::NoCredential));
    assert!(
        m.check_config(&json!([])).is_err(),
        "a check needs a credential too"
    );
    // A worker whose own file names one has no problem with `none`.
    github().take(&answer("none", json!([]))).unwrap();
    assert_eq!(github().current().1.problem, None);
}

#[test]
fn a_pasted_token_opens_with_the_workers_key_and_replaces_the_files_credential() {
    let mine = key(1);
    let m = bare(Some(key(1)));
    let (answer, envelope) = sealed(3, &[&mine, &key(2)], b"ghp_pasted\n");
    assert_eq!(Managed::sealed_wanted(&answer), Some(("gh".to_owned(), 3)));
    assert!(
        m.take(&answer).is_err(),
        "the envelope must be fetched first"
    );
    assert!(m.take_sealed(&answer, Some(&envelope)).unwrap());
    let (_, assigned) = m.current();
    assert_eq!(assigned.problem, None);
    assert!(assigned.sealed);
    let cfg = m.config(&assigned);
    let gh = cfg.github.unwrap();
    let file = gh.token_file.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"ghp_pasted", "trimmed");
    assert!(gh.app.is_none() && gh.token_env.is_none());
    assert!(
        !m.take_sealed(&answer, Some(&envelope)).unwrap(),
        "a repeat is no change"
    );

    // A rotation opens the next version; the one before stays a while for
    // the source being replaced, the one before that goes.
    let (next, env4) = sealed(4, &[&mine], b"ghp_second");
    assert!(m.take_sealed(&next, Some(&env4)).unwrap());
    let (third, env5) = sealed(5, &[&mine], b"ghp_third");
    assert!(m.take_sealed(&third, Some(&env5)).unwrap());
    assert!(!file.exists());
    m.forget_secrets();
    let (_, assigned) = m.current();
    assert!(!assigned.secret.as_ref().unwrap().exists());
}

#[test]
fn a_secret_sealed_to_other_keys_or_without_a_key_is_a_problem_not_a_crash() {
    let (answer, envelope) = sealed(1, &[&key(2)], b"ghp_x");
    let m = bare(Some(key(1)));
    m.take_sealed(&answer, Some(&envelope)).unwrap();
    assert_eq!(m.current().1.problem, Some(Problem::NotARecipient));
    let m = bare(None);
    m.take_sealed(&answer, Some(&envelope)).unwrap();
    assert_eq!(m.current().1.problem, Some(Problem::NoWorkerKey));
    assert_eq!(Problem::NoWorkerKey.name(), "no_worker_key");

    // An envelope for another version than the answer names is refused.
    let (_, old) = sealed(2, &[&key(1)], b"ghp_x");
    let m = bare(Some(key(1)));
    assert!(m.take_sealed(&answer, Some(&old)).is_err());
    assert_eq!(m.generation(), 0);
}

#[test]
fn an_app_on_the_connection_signs_in_with_the_pasted_private_key() {
    let mine = key(1);
    let m = bare(Some(key(1)));
    let (mut answer, envelope) = sealed(1, &[&mine], b"-----BEGIN PRIVATE KEY-----\nabc\n");
    answer["connection"]["app"] = json!({ "id": "12345", "installation_org": "GetFelix" });
    m.take_sealed(&answer, Some(&envelope)).unwrap();
    let (_, assigned) = m.current();
    let gh = m.config(&assigned).github.unwrap();
    let app = gh.app.unwrap();
    assert_eq!(app.id, "12345");
    assert!(matches!(app.installation, Installation::Org(ref o) if o == "GetFelix"));
    assert_eq!(Some(app.private_key_file), assigned.secret.clone());
    assert!(gh.token_file.is_none());
    m.forget_secrets();
}

fn holder(seed: u8, trusted: &[String]) -> Arc<Managed> {
    let cfg = json!({
        "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
        "github": { "token_env": "G" },
        "trusted_keys": trusted,
    });
    let cfg = Config::parse(&cfg.to_string()).unwrap();
    Managed::with_key(cfg, Some(SecretKey::from_bytes([seed; 32])))
}

#[test]
fn a_secret_is_sealed_again_only_to_keys_the_operator_pinned() {
    let [old, new, challenge] = [1u8, 2, 9].map(|s| SecretKey::from_bytes([s; 32]));
    let mut n = 0u8;
    let mut fill = |b: &mut [u8]| {
        for x in b {
            n = n.wrapping_add(37);
            *x = n;
        }
    };
    let envelope = seal("t", "gh", 2, &[old.public()], b"ghp_secret", &mut fill).unwrap();
    let ask = |keys: &[&SecretKey]| {
        let keys: Vec<Value> = keys
            .iter()
            .map(|k| json!({ "id": "ignored", "public": k.public().to_base64() }))
            .collect();
        let answer = json!({ "reseal": [{
            "connection": "gh", "version": 2,
            "challenge": challenge.public().to_base64(), "keys": keys,
        }] });
        reseals(&answer).remove(0)
    };
    let r = ask(&[&old, &new]);

    // Not pinned: the key is named and nothing is sealed.
    let m = holder(1, &[]);
    assert_eq!(m.pins(&r), Pins::Missing(vec![new.public().fingerprint()]));
    assert_eq!(m.reseal(&r, &envelope, &mut fill).unwrap(), None);

    let pinned = new.public().fingerprint().replace(' ', "").to_uppercase();
    let m = holder(1, std::slice::from_ref(&pinned));
    assert_eq!(m.pins(&r), Pins::Ready);
    let body = m.reseal(&r, &envelope, &mut fill).unwrap().unwrap();
    let sealed: Envelope = serde_json::from_value(body["envelope"].clone()).unwrap();
    assert_eq!((sealed.team.as_str(), sealed.version), ("t", 2));
    assert_eq!(sealed.open(&new).unwrap(), b"ghp_secret");
    assert_eq!(body["key"], old.public().id().as_str());
    // The proof is one the challenge's holder can check.
    assert_eq!(
        body["proof"].as_str(),
        reseal_proof(&challenge, &old.public(), &sealed).as_deref()
    );

    // A worker whose key is not active, or cannot open it, does nothing.
    assert_eq!(holder(3, &[pinned]).pins(&r), Pins::NotMine);
    let m = holder(2, &[old.public().fingerprint()]);
    assert_eq!(m.reseal(&r, &envelope, &mut fill).unwrap(), None);
}

#[test]
fn a_trusted_key_that_is_not_a_fingerprint_refuses_the_file() {
    let cfg = json!({
        "tracker": { "url": "http://t", "token_env": "T", "group": "g1" },
        "github": { "token_env": "G" },
        "trusted_keys": ["kdeadbeef"],
    });
    let e = Config::parse(&cfg.to_string()).err().unwrap();
    assert!(e.to_string().contains("trusted_keys"), "{e}");
}
