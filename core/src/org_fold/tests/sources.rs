use serde_json::json;

use super::*;
use crate::org::{Access, ConnectedSource as Connect, ConnectionApp, ORG_FORMAT_V3};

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
        app: None,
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
    // A sealed secret is format 5, so a format 3 org refuses it for that.
    assert_eq!(
        s.check(&log(conn("a", "gh", "github", Some("sealed:gh")))),
        Err(OrgRefusal::Format)
    );
    for bad in ["file:../etc/passwd", "file:", "ghp_token"] {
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

fn v5() -> OrgState {
    let mut s = raised();
    s.apply(&at(5, OrgRecord::FormatRaised { to: 5 })).unwrap();
    s
}
fn worker_key(seed: u8) -> crate::sealed::PublicKey {
    crate::sealed::SecretKey::from_bytes([seed; 32]).public()
}
fn add_key(t: &str, group: &str, public: &crate::sealed::PublicKey) -> OrgRecord {
    OrgRecord::IngestKeyAdded {
        team: team(t),
        group: key(group),
        key: key(&public.id()),
        public: public.to_base64(),
    }
}

#[test]
fn a_sealed_secret_names_its_own_connection() {
    let mut s = v5();
    assert_eq!(
        s.check(&log(conn("a", "gh", "github", Some("sealed:other")))),
        Err(OrgRefusal::BadSecret)
    );
    s.apply(&log(conn("a", "gh", "github", Some("file:gh-token"))))
        .unwrap();
    s.apply(&log(conn("a", "gh", "github", Some("sealed:gh"))))
        .unwrap();
    let c = s.connection(&team("a"), &key("gh")).unwrap();
    assert_eq!(
        (c.secret.as_deref(), c.secret_version),
        (Some("sealed:gh"), 2)
    );
    // A new paste is a rotation of the same reference.
    let rotate = OrgRecord::ConnectionRotated {
        team: team("a"),
        name: key("gh"),
        version: 3,
    };
    assert_eq!(s.apply(&log(rotate)), Ok(Applied::Changed));
}

#[test]
fn an_app_needs_github_and_its_private_key() {
    let mut s = v5();
    let app = |secret: Option<&str>, vendor: &str, app: ConnectionApp| {
        let mut r = conn("a", "gh", vendor, secret);
        if let OrgRecord::ConnectionSet { app: a, .. } = &mut r {
            *a = Some(app);
        }
        r
    };
    let good = ConnectionApp {
        id: "123".into(),
        installation_id: Some(456),
        installation_org: None,
    };
    let by_org = ConnectionApp {
        id: "123".into(),
        installation_id: None,
        installation_org: Some("acme".into()),
    };
    let neither = ConnectionApp {
        id: "123".into(),
        installation_id: None,
        installation_org: None,
    };
    for (record, want) in [
        (
            app(None, "github", good.clone()),
            Err(OrgRefusal::BadSecret),
        ),
        (
            app(Some("none"), "github", good.clone()),
            Err(OrgRefusal::BadSecret),
        ),
        (
            app(Some("sealed:gh"), "gitlab", good.clone()),
            Err(OrgRefusal::BadSecret),
        ),
        (
            app(Some("sealed:gh"), "github", neither),
            Err(OrgRefusal::BadSecret),
        ),
        (
            app(Some("sealed:gh"), "github", by_org),
            Ok(Applied::Changed),
        ),
        (
            app(Some("sealed:gh"), "github", good.clone()),
            Ok(Applied::Changed),
        ),
    ] {
        assert_eq!(s.check(&log(record)), want);
    }
    s.apply(&log(app(Some("sealed:gh"), "github", good.clone())))
        .unwrap();
    let c = s.connection(&team("a"), &key("gh")).unwrap();
    assert_eq!(c.app.as_ref(), Some(&good));
}

#[test]
fn worker_keys_are_added_and_retired_per_group() {
    let mut s = v5();
    let one = worker_key(1);
    let two = worker_key(2);
    assert_eq!(s.apply(&log(add_key("a", "g", &one))), Ok(Applied::Changed));
    assert_eq!(
        s.apply(&log(add_key("a", "g", &one))),
        Ok(Applied::Unchanged)
    );
    assert_eq!(s.apply(&log(add_key("a", "g", &two))), Ok(Applied::Changed));
    let ids: Vec<_> = s
        .group_keys(&team("a"), &key("g"))
        .map(|(k, _)| k.as_str().to_owned())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&one.id()));
    // Another team's group of the same name holds none of them.
    assert_eq!(s.group_keys(&team("b"), &key("g")).count(), 0);
    // A key whose id is not its own, or that is not a key, is refused.
    let mut wrong = add_key("a", "g", &one);
    if let OrgRecord::IngestKeyAdded { key: k, .. } = &mut wrong {
        *k = key(&two.id());
    }
    assert_eq!(s.check(&log(wrong)), Err(OrgRefusal::BadKey));
    let junk = OrgRecord::IngestKeyAdded {
        team: team("a"),
        group: key("g"),
        key: key(&one.id()),
        public: "not-a-key".into(),
    };
    assert_eq!(s.check(&log(junk)), Err(OrgRefusal::BadKey));
    let retire = |k: &crate::sealed::PublicKey| OrgRecord::IngestKeyRetired {
        team: team("a"),
        group: key("g"),
        key: key(&k.id()),
    };
    assert_eq!(s.apply(&log(retire(&one))), Ok(Applied::Changed));
    assert_eq!(s.apply(&log(retire(&one))), Ok(Applied::Unchanged));
    assert_eq!(s.group_keys(&team("a"), &key("g")).count(), 1);
    // Format 3 orgs do not know keys yet.
    assert_eq!(
        v3().check(&log(add_key("a", "g", &one))),
        Err(OrgRefusal::Format)
    );
}

#[test]
fn a_group_holds_a_bounded_number_of_keys() {
    let mut s = v5();
    for seed in 1..=crate::org::MAX_KEYS_PER_GROUP as u8 {
        s.apply(&log(add_key("a", "g", &worker_key(seed)))).unwrap();
    }
    assert_eq!(
        s.check(&log(add_key("a", "g", &worker_key(200)))),
        Err(OrgRefusal::TooMany)
    );
}
