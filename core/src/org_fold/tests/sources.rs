use serde_json::json;

use super::*;
use crate::org::{Access, ConnectedSource as Connect, ORG_FORMAT_V3};

fn v3() -> OrgState {
    let mut s = raised();
    s.apply(&at(3, OrgRecord::FormatRaised { to: 3 })).unwrap();
    s
}
fn conn(t: &str, name: &str, vendor: &str, secret: Option<&str>) -> OrgRecord {
    OrgRecord::ConnectionSet {
        team: team(t),
        name: key(name),
        vendor: vendor.into(),
        group: key(&format!("{name}-g")),
        pool: key("pool"),
        sources: vec![],
        secret: secret.map(str::to_owned),
    }
}
fn connect(t: &str, name: &str, sources: Vec<Connect>) -> OrgRecord {
    OrgRecord::SourcesConnected {
        team: team(t),
        connection: key(name),
        sources,
    }
}
fn with_rules(source: &str, rules: serde_json::Value) -> Connect {
    Connect {
        source: source.into(),
        level: Access::Read,
        template: None,
        overrides: Default::default(),
        rules: rules.as_array().unwrap().clone(),
    }
}
fn bugs() -> serde_json::Value {
    json!([{"name": "bugs", "mode": "propose", "labels_all": ["bug"]}])
}

#[test]
fn format_3_records_wait_for_the_raise() {
    let mut s = raised();
    let c = conn("a", "gh", "github", Some("file:gh-token"));
    assert_eq!(OrgLogged::new(1, key("ana"), c.clone()).v, ORG_FORMAT_V3);
    assert_eq!(s.apply(&log(c)), Err(OrgRefusal::Format));
    // Without a secret it is the format 2 record it always was.
    assert_eq!(
        s.apply(&log(conn("a", "gh", "github", None))),
        Ok(Applied::Changed)
    );
}

#[test]
fn connecting_sources_takes_them_paused_with_their_rules() {
    let mut s = v3();
    s.apply(&log(conn("a", "gh", "github", Some("file:gh-token"))))
        .unwrap();
    let r = connect("a", "gh", vec![with_rules("github:o/new", bugs())]);
    assert_eq!(s.apply(&log(r.clone())), Ok(Applied::Changed));
    assert_eq!(s.apply(&log(r)), Ok(Applied::Unchanged), "a retried batch");
    assert_eq!(s.source_owner("github:o/new"), Some(&team("a")));
    assert!(s.connected("github:o/new").unwrap().paused);
    assert_eq!(
        s.connection(&team("a"), &key("gh")).unwrap().sources,
        vec!["github:o/new".to_string()]
    );
    let rules = s.effective_rules("github:o/new").unwrap();
    assert_eq!(rules[0]["repo"], "o/new");
    assert_eq!(rules[0]["name"], "bugs@o/new");
    assert!(s.has_connected(&team("a")));
    assert!(!s.has_connected(&team("b")));
}

#[test]
fn a_connect_batch_is_checked_whole() {
    let mut s = v3();
    s.apply(&log(conn("a", "gh", "github", None))).unwrap();
    let one = |src: &str| connect("a", "gh", vec![with_rules(src, bugs())]);
    assert_eq!(
        s.check(&log(one("github:o/two"))),
        Err(OrgRefusal::SourceOwned)
    );
    assert_eq!(
        s.check(&log(one("jira:s/P"))),
        Err(OrgRefusal::UnknownSource)
    );
    assert_eq!(
        s.check(&log(connect(
            "b",
            "gh",
            vec![with_rules("github:o/x", bugs())]
        ))),
        Err(OrgRefusal::UnknownConnection)
    );
    let many = (0..101)
        .map(|i| with_rules(&format!("github:o/r{i}"), bugs()))
        .collect();
    assert_eq!(
        s.check(&log(connect("a", "gh", many))),
        Err(OrgRefusal::TooMany)
    );
    let big = json!([{"name": "big", "mode": "propose", "labels_all": ["x".repeat(3000)]}]);
    let heavy = (0..100)
        .map(|i| with_rules(&format!("github:o/r{i}"), big.clone()))
        .collect();
    assert_eq!(
        s.check(&log(connect("a", "gh", heavy))),
        Err(OrgRefusal::TooBig)
    );
    let elsewhere = json!([{"name": "x", "repo": "o/other", "mode": "propose"}]);
    assert_eq!(
        s.check(&log(connect(
            "a",
            "gh",
            vec![with_rules("github:o/x", elsewhere)]
        ))),
        Err(OrgRefusal::BadRules),
        "a rule names only its own source"
    );
    let unknown = json!([{"name": "x", "mode": "propose", "nope": 1}]);
    assert_eq!(
        s.check(&log(connect(
            "a",
            "gh",
            vec![with_rules("github:o/x", unknown)]
        ))),
        Err(OrgRefusal::BadRules)
    );
}

#[test]
fn write_back_needs_a_write_level() {
    let mut s = v3();
    s.apply(&log(conn("a", "gl", "gitlab", None))).unwrap();
    let comment = json!([{"name": "c", "mode": "propose", "comment": true}]);
    let mut src = with_rules("gitlab:g/p", comment.clone());
    assert_eq!(
        s.check(&log(connect("a", "gl", vec![src.clone()]))),
        Err(OrgRefusal::ReadOnly)
    );
    src.level = Access::Write;
    s.apply(&log(connect("a", "gl", vec![src]))).unwrap();

    // A template change that would write to a read-only source is refused.
    let template = |rules: serde_json::Value| OrgRecord::RulesTemplateSet {
        team: team("a"),
        name: key("std"),
        rules: rules.as_array().unwrap().clone(),
    };
    s.apply(&log(template(json!([{"name": "t", "mode": "propose"}]))))
        .unwrap();
    let reader = Connect {
        source: "gitlab:g/q".into(),
        level: Access::Read,
        template: Some(key("std")),
        overrides: Default::default(),
        rules: vec![],
    };
    s.apply(&log(connect("a", "gl", vec![reader]))).unwrap();
    assert_eq!(s.effective_rules("gitlab:g/q").unwrap()[0]["repo"], "g/q");
    assert_eq!(s.check(&log(template(comment))), Err(OrgRefusal::ReadOnly));
    let named = json!([{"name": "t", "repo": "g/q", "mode": "propose"}]);
    assert_eq!(s.check(&log(template(named))), Err(OrgRefusal::BadRules));
}

#[test]
fn rules_set_replaces_a_connected_sources_rules() {
    let mut s = v3();
    s.apply(&log(conn("a", "gh", "github", None))).unwrap();
    s.apply(&log(connect(
        "a",
        "gh",
        vec![with_rules("github:o/new", bugs())],
    )))
    .unwrap();
    let set = |t: &str, rules: serde_json::Value| OrgRecord::RulesSet {
        team: team(t),
        source: "github:o/new".into(),
        template: None,
        overrides: Default::default(),
        rules: rules.as_array().unwrap().clone(),
    };
    assert_eq!(s.apply(&log(set("a", bugs()))), Ok(Applied::Unchanged));
    let feats = json!([{"name": "feats", "mode": "admit", "labels_any": ["f"]}]);
    assert_eq!(s.apply(&log(set("a", feats))), Ok(Applied::Changed));
    assert_eq!(
        s.effective_rules("github:o/new").unwrap()[0]["name"],
        "feats@o/new"
    );
    assert_eq!(
        s.check(&log(set("b", bugs()))),
        Err(OrgRefusal::UnknownSource)
    );
    let mut templated = set("a", json!([]));
    if let OrgRecord::RulesSet { template, .. } = &mut templated {
        *template = Some(key("missing"));
    }
    assert_eq!(s.check(&log(templated)), Err(OrgRefusal::UnknownTemplate));
}

#[test]
fn pause_resume_and_remove_act_on_a_batch() {
    let mut s = v3();
    s.apply(&log(conn("a", "gh", "github", None))).unwrap();
    s.apply(&log(connect(
        "a",
        "gh",
        vec![
            with_rules("github:o/x", bugs()),
            with_rules("github:o/y", bugs()),
        ],
    )))
    .unwrap();
    let batch = vec!["github:o/x".to_string(), "github:o/y".to_string()];
    let paused = OrgRecord::SourcePaused {
        team: team("a"),
        sources: batch.clone(),
    };
    assert_eq!(s.apply(&log(paused.clone())), Ok(Applied::Unchanged));
    let resumed = OrgRecord::SourceResumed {
        team: team("a"),
        sources: batch.clone(),
    };
    assert_eq!(s.apply(&log(resumed)), Ok(Applied::Changed));
    assert!(!s.connected("github:o/x").unwrap().paused);
    assert_eq!(s.apply(&log(paused)), Ok(Applied::Changed));

    // A connection serving a source stays.
    let gone = OrgRecord::ConnectionRemoved {
        team: team("a"),
        name: key("gh"),
    };
    assert_eq!(
        s.check(&log(gone.clone())),
        Err(OrgRefusal::ConnectionInUse)
    );
    // A connection_set may not drop a connected source either.
    assert_eq!(
        s.check(&log(connection("a", "gh", "gh-g", &["github:o/one"]))),
        Err(OrgRefusal::ConnectionInUse)
    );

    let removed = OrgRecord::SourceRemoved {
        team: team("a"),
        sources: batch,
    };
    assert_eq!(s.apply(&log(removed.clone())), Ok(Applied::Changed));
    assert_eq!(s.apply(&log(removed)), Ok(Applied::Unchanged));
    assert!(s.is_removed(&team("a"), "github:o/x"));
    assert!(s.connected("github:o/x").is_none());
    assert_eq!(s.source_owner("github:o/x"), None);
    assert!(
        s.connection(&team("a"), &key("gh"))
            .unwrap()
            .sources
            .is_empty()
    );
    assert_eq!(s.apply(&log(gone)), Ok(Applied::Changed));
    // Another team may take it now.
    s.apply(&log(source("b", "github:o/x"))).unwrap();
    assert!(!s.is_removed(&team("a"), "github:o/x"));
    let foreign = OrgRecord::SourceRemoved {
        team: team("a"),
        sources: vec!["github:o/x".into()],
    };
    assert_eq!(s.check(&log(foreign)), Err(OrgRefusal::UnknownSource));
}

#[test]
fn a_secret_is_a_reference_and_rotation_moves_on() {
    let mut s = v3();
    for bad in ["sealed:abc", "file:../etc/passwd", "file:", "ghp_token"] {
        assert_eq!(
            s.check(&log(conn("a", "gh", "github", Some(bad)))),
            Err(OrgRefusal::BadSecret),
            "{bad}"
        );
    }
    s.apply(&log(conn("a", "gh", "github", Some("file:gh-token"))))
        .unwrap();
    let c = s.connection(&team("a"), &key("gh")).unwrap();
    assert_eq!(
        (c.secret.as_deref(), c.secret_version),
        (Some("file:gh-token"), 1)
    );
    let rotate = |version| OrgRecord::ConnectionRotated {
        team: team("a"),
        name: key("gh"),
        version,
    };
    assert_eq!(s.apply(&log(rotate(1))), Ok(Applied::Unchanged));
    assert_eq!(s.apply(&log(rotate(2))), Ok(Applied::Changed));
    assert_eq!(s.check(&log(rotate(1))), Err(OrgRefusal::BadSecret));
    // Setting it again keeps the version; a new reference moves it on.
    s.apply(&log(conn("a", "gh", "github", Some("file:gh-token"))))
        .unwrap();
    assert_eq!(
        s.connection(&team("a"), &key("gh")).unwrap().secret_version,
        2
    );
    s.apply(&log(conn("a", "gh", "github", Some("file:other"))))
        .unwrap();
    assert_eq!(
        s.connection(&team("a"), &key("gh")).unwrap().secret_version,
        3
    );
}

#[test]
fn every_vendor_connects_with_its_own_rules_checked() {
    let mut s = v3();
    let cases = [
        (
            "jira",
            "jira:acme/PROJ",
            json!([{"name": "j", "mode": "admit", "jql": "labels = a"}]),
        ),
        (
            "ado",
            "ado:org/Proj",
            json!([{"name": "a", "mode": "admit", "ado_query": "Shared Queries/Agent"}]),
        ),
        (
            "gitlab",
            "gitlab:g/sub/p",
            json!([{"name": "g", "mode": "admit", "labels_all": ["bug"]}]),
        ),
    ];
    for (vendor, source, rules) in cases {
        s.apply(&log(conn("a", vendor, vendor, Some("none"))))
            .unwrap();
        let r = connect("a", vendor, vec![with_rules(source, rules)]);
        assert_eq!(s.apply(&log(r)), Ok(Applied::Changed), "{vendor}");
        assert!(s.effective_rules(source).is_some());
    }
    // A Jira rule with no jql, or a source in the wrong shape, is refused.
    let r = connect("a", "jira", vec![with_rules("jira:acme/OTHER", bugs())]);
    assert_eq!(s.apply(&log(r)), Err(OrgRefusal::BadRules));
    let r = connect("a", "ado", vec![with_rules("ado:org", bugs())]);
    assert_eq!(s.apply(&log(r)), Err(OrgRefusal::UnknownSource));
    let why = s
        .explain_rules(
            &team("a"),
            &key("jira"),
            "jira:acme/OTHER",
            Access::Read,
            &with_rules("jira:acme/OTHER", bugs()).choice(),
        )
        .unwrap();
    assert!(why.contains("jql"), "{why}");
}
