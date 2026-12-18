use super::*;

fn rule(json: serde_json::Value) -> Rule {
    serde_json::from_value(json).unwrap()
}

#[test]
fn vendor_fields_stay_with_their_vendor() {
    let jql = rule(serde_json::json!({"name": "a", "repo": "site/P", "mode": "admit", "jql": "x"}));
    assert!(check_rules("jira", std::slice::from_ref(&jql)).is_ok());
    let err = check_rules("github", &[jql]).unwrap_err();
    assert!(err.contains("jql and components are for jira"), "{err}");
    let write =
        rule(serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit", "comment": true}));
    assert!(check_rules("github", &[write]).is_err());
}

#[test]
fn names_are_unique_and_skip_is_short() {
    let r = rule(serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit"}));
    let err = check_rules("github", &[r.clone(), r]).unwrap_err();
    assert!(err.contains("listed twice"), "{err}");
    let long = rule(serde_json::json!({
        "name": "x".repeat(121), "repo": "o/r", "mode": "admit", "triage": "skip"
    }));
    assert!(check_rules("github", &[long]).is_err());
}

#[test]
fn writes_back_counts_opened_prerequisites() {
    let r = rule(
        serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit", "open_prerequisites": true}),
    );
    assert!(r.writes_back());
}

#[test]
fn each_vendor_names_its_sources_in_its_own_shape() {
    assert_eq!(source_repo("github", "github:o/r"), Ok("o/r"));
    assert_eq!(source_repo("gitlab", "gitlab:g/sub/p"), Ok("g/sub/p"));
    assert_eq!(source_repo("jira", "jira:acme/PROJ"), Ok("acme/PROJ"));
    assert_eq!(
        source_repo("ado", "ado:org/My Project"),
        Ok("org/My Project")
    );
    for (vendor, bad) in [
        ("github", "github:o/r/x"),
        ("github", "gitlab:o/r"),
        ("jira", "jira:acme/PROJ/x"),
        ("ado", "ado:org"),
        ("gitlab", "gitlab:g//p"),
        ("github", "github:o/.."),
        ("svn", "svn:o/r"),
    ] {
        assert!(source_repo(vendor, bad).is_err(), "{bad}");
    }
}

#[test]
fn every_vendors_full_rule_schema_resolves_for_a_source() {
    let none = serde_json::Map::new();
    let cases = [
        (
            "jira",
            "jira:acme/PROJ",
            serde_json::json!({"name": "j", "mode": "propose", "jql": "labels = agent",
                "components": {"api": "o/api"}, "transition_on_pr": "In Review",
                "comment": true, "link_pr": true, "milestone_tiers": {"1.0": 0}}),
        ),
        (
            "ado",
            "ado:org/Proj",
            serde_json::json!({"name": "a", "mode": "admit", "ado_query": "Shared Queries/Agent",
                "area_paths": {"Proj\\Api": "o/api"}, "labels_any": ["agent"],
                "transition_on_merge": "Closed"}),
        ),
        (
            "gitlab",
            "gitlab:g/sub/p",
            serde_json::json!({"name": "g", "mode": "admit", "labels_all": ["bug"],
                "labels_excluded": ["wontfix"], "transition_on_merge": "close", "comment": true}),
        ),
        (
            "github",
            "github:o/r",
            serde_json::json!({"name": "h", "mode": "admit", "labels_all": ["bug"],
                "priority_labels": {"p0": 0}, "label_types": {"bug": "bug"}, "cap": 5}),
        ),
    ];
    for (vendor, source, rule) in cases {
        let (out, parsed) = resolve_rules(vendor, source, None, &none, &[rule]).unwrap();
        let repo = source.split_once(':').unwrap().1;
        assert_eq!(out[0]["repo"], repo);
        assert_eq!(parsed[0].repo, repo);
        assert!(parsed[0].name.ends_with(&format!("@{repo}")));
    }
}

#[test]
fn source_rules_are_refused_with_the_reason() {
    let none = serde_json::Map::new();
    let jql = serde_json::json!({"name": "a", "mode": "admit", "jql": "x"});
    let err = resolve_rules(
        "github",
        "github:o/r",
        None,
        &none,
        std::slice::from_ref(&jql),
    )
    .unwrap_err();
    assert!(err.contains("jql and components are for jira"), "{err}");
    let order = serde_json::json!({"name": "a", "mode": "admit", "jql": "x ORDER BY key"});
    let err = resolve_rules("jira", "jira:s/P", None, &none, &[order]).unwrap_err();
    assert!(err.contains("ORDER BY"), "{err}");
    let other = serde_json::json!({"name": "a", "mode": "admit", "repo": "o/other"});
    let err = resolve_rules("github", "github:o/r", None, &none, &[other]).unwrap_err();
    assert!(err.contains("the source's own"), "{err}");
    let typo = serde_json::json!({"name": "a", "mode": "admit", "lables_all": []});
    let err = resolve_rules("github", "github:o/r", None, &none, &[typo]).unwrap_err();
    assert!(err.contains("lables_all"), "{err}");
    let mut over = serde_json::Map::new();
    over.insert("cap".into(), 3.into());
    let err = resolve_rules("jira", "jira:s/P", None, &over, &[jql]).unwrap_err();
    assert!(err.contains("template"), "{err}");
}

#[test]
fn a_template_names_no_repo_and_takes_overrides() {
    let t = vec![serde_json::json!({"name": "bugs", "mode": "propose", "labels_all": ["bug"]})];
    assert!(check_template(&t).is_ok());
    let with_repo = vec![serde_json::json!({"name": "b", "mode": "admit", "repo": "o/r"})];
    assert!(
        check_template(&with_repo)
            .unwrap_err()
            .contains("names no repo")
    );
    let mut over = serde_json::Map::new();
    over.insert("cap".into(), 3.into());
    let (out, parsed) = resolve_rules("gitlab", "gitlab:g/p", Some(&t), &over, &[]).unwrap();
    assert_eq!(out[0]["cap"], 3);
    assert_eq!(parsed[0].cap, Some(3));
    let both = resolve_rules("gitlab", "gitlab:g/p", Some(&t), &over, &t).unwrap_err();
    assert!(both.contains("not both"), "{both}");
}

#[test]
fn a_read_only_source_runs_no_rule_that_writes_back() {
    let r = rule(
        serde_json::json!({"name": "a", "repo": "s/P", "mode": "admit", "jql": "x",
        "link_pr": true}),
    );
    assert!(read_only_problem(&[r]).unwrap().contains("read only"));
}

#[test]
fn outside_authors_is_a_github_setting_that_defaults_to_proposing() {
    let gated = rule(serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit"}));
    assert_eq!(gated.outside_authors, None);
    let open = rule(
        serde_json::json!({"name": "a", "repo": "o/r", "mode": "admit", "outside_authors": "admit"}),
    );
    assert_eq!(open.outside_authors, Some(Mode::Admit));
    assert!(check_rules("github", std::slice::from_ref(&open)).is_ok());
    let err = check_rules("gitlab", &[open]).unwrap_err();
    assert!(err.contains("outside_authors is for github"), "{err}");
}

#[test]
fn deploy_environments_are_valid_names_and_at_most_eight() {
    let with = |envs: serde_json::Value| {
        rule(serde_json::json!({
            "name": "a", "repo": "o/r", "mode": "admit", "deploy_environments": envs
        }))
    };
    assert!(
        check_rules(
            "github",
            &[with(serde_json::json!(["production", "staging"]))]
        )
        .is_ok()
    );
    assert!(check_rules("github", &[with(serde_json::json!(["bad env!"]))]).is_err());
    let nine: Vec<String> = (0..9).map(|i| format!("e{i}")).collect();
    assert!(check_rules("github", &[with(serde_json::json!(nine))]).is_err());
}

#[test]
fn an_open_filter_warns_under_admit_and_not_under_propose() {
    let open = |mode: &str| rule(serde_json::json!({ "name": "all", "repo": "o/r", "mode": mode }));
    let warns = |r: Rule| {
        rule_findings("github", &[r])
            .iter()
            .any(|f| f.message.contains("takes every open issue"))
    };
    assert!(warns(open("admit")));
    // Every import waits in Triage for a person, so reading everything is the intended start.
    assert!(!warns(open("propose")));
}
