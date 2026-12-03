use super::*;

#[test]
fn a_token_maps_to_its_agent_or_person() {
    let tokens = Tokens::parse(r#"{"agents":{"t-w1":"w1"},"people":{"t-gab":"gabriel"}}"#).unwrap();
    assert!(matches!(tokens.who("t-w1"), Some(Caller::Agent(a)) if a.as_str() == "w1"));
    assert!(matches!(tokens.who("t-gab"), Some(Caller::Person(p)) if p.as_str() == "gabriel"));
    assert!(tokens.who("other").is_none());
}

#[test]
fn a_bad_agent_name_is_refused_at_load() {
    assert!(Tokens::parse(r#"{"agents":{"t":"has-dash"}}"#).is_err());
}

#[test]
fn a_token_listed_twice_or_for_both_kinds_is_refused() {
    assert!(Tokens::parse(r#"{"agents":{"t":"w1","t":"w2"}}"#).is_err());
    assert!(Tokens::parse(r#"{"agents":{"t":"w1"},"people":{"t":"gab"}}"#).is_err());
    assert!(Tokens::parse(r#"{"agents":{"":"w1"}}"#).is_err());
}

#[test]
fn an_ingest_worker_can_be_tied_to_a_source() {
    let tokens = Tokens::parse(
        r#"{"ingest":{"t-gh":"ingest-gh","t-jira":"ingest-jira","t-ado":"ingest-ado","t-gl":"ingest-gl"},"ingest_sources":{"ingest-gh":"github","ingest-jira":"jira","ingest-ado":"ado","ingest-gl":"gitlab"}}"#,
    )
    .unwrap();
    let source = |t| match tokens.who(t) {
        Some(Caller::Ingest(w)) => w.source,
        _ => panic!("not an ingest token"),
    };
    assert_eq!(source("t-gh").as_deref(), Some("github"));
    assert_eq!(source("t-jira").as_deref(), Some("jira"));
    assert_eq!(source("t-ado").as_deref(), Some("ado"));
    assert_eq!(source("t-gl").as_deref(), Some("gitlab"));
    // A tie for a name that is no ingest worker, or to a bad source, is a mistake.
    assert!(Tokens::parse(r#"{"ingest":{"t":"a"},"ingest_sources":{"b":"github"}}"#).is_err());
    assert!(Tokens::parse(r#"{"ingest":{"t":"a"},"ingest_sources":{"a":"Not A Key"}}"#).is_err());
    // A source Felix has no worker for is refused at startup.
    assert!(Tokens::parse(r#"{"ingest":{"t":"a"},"ingest_sources":{"a":"bitbucket"}}"#).is_err());
}

#[test]
fn once_one_worker_is_tied_every_worker_must_be() {
    let one_left = r#"{"ingest":{"t1":"a","t2":"b"},"ingest_sources":{"a":"github"}}"#;
    assert!(Tokens::parse(one_left).is_err());
    // With no ties at all, workers stay untied.
    let tokens = Tokens::parse(r#"{"ingest":{"t1":"a","t2":"b"}}"#).unwrap();
    assert!(matches!(tokens.who("t1"), Some(Caller::Ingest(w)) if w.source.is_none()));
}

#[test]
fn an_unknown_key_in_the_token_file_is_refused() {
    assert!(Tokens::parse(r#"{"ingest":{"t":"a"},"ingest_source":{"a":"github"}}"#).is_err());
}

#[cfg(unix)]
#[test]
fn the_token_file_must_be_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("tokens-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tokens.json");
    std::fs::write(&path, r#"{"agents":{"t":"w1"}}"#).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Tokens::load(&path).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Tokens::load(&path).is_ok());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert!(Tokens::load(&path).is_ok());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert!(Tokens::load(&path).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn tokens_of_other_lengths_or_with_a_shared_prefix_do_not_match() {
    let tokens = Tokens::parse(r#"{"agents":{"abcdef":"w1"}}"#).unwrap();
    assert!(tokens.who("abcde").is_none());
    assert!(tokens.who("abcdefg").is_none());
    assert!(tokens.who("abcdeg").is_none());
    assert!(tokens.who("abcdef").is_some());
}

#[test]
fn grants_name_agents_and_source_repo_pairs() {
    let ok =
        Tokens::parse(r#"{"agents":{"t":"w1"},"grants":{"w1":["github:GetFelix/felix-gateway"]}}"#)
            .unwrap();
    assert_eq!(
        ok.grants()["w1"],
        [kbl_core::work::Target {
            source: "github".into(),
            repo: "GetFelix/felix-gateway".into(),
        }]
    );
    assert!(Tokens::parse(r#"{"agents":{"t":"w1"},"grants":{"w2":["github:a/b"]}}"#).is_err());
    // A grant names its source, so a bare repo is refused.
    for bad in [
        "*",
        "a/b",
        ":a/b",
        "github:a",
        "github:a/b/c",
        "github:/b",
        "git hub:a/b",
        "github:a/b:c",
    ] {
        let text = format!(r#"{{"agents":{{"t":"w1"}},"grants":{{"w1":["{bad}"]}}}}"#);
        assert!(Tokens::parse(&text).is_err(), "{bad}");
    }
    assert!(
        Tokens::parse(r#"{"agents":{"t":"w1"}}"#)
            .unwrap()
            .grants()
            .is_empty()
    );
}

#[test]
fn emails_name_people_once_and_match_without_case() {
    let tokens = Tokens::parse(
        r#"{"people":{"t1":"gab","t2":"ana"},"emails":{"gab":"Gab@Example.com","ana":["ana@a.example","ana@b.example"]}}"#,
    )
    .unwrap();
    assert_eq!(
        tokens.person_by_email("gab@example.COM").unwrap().as_str(),
        "gab"
    );
    assert_eq!(
        tokens.person_by_email("ana@b.example").unwrap().as_str(),
        "ana"
    );
    assert!(tokens.person_by_email("nobody@example.com").is_none());
    for bad in [
        r#"{"people":{"t1":"gab"},"emails":{"kim":"kim@example.com"}}"#,
        r#"{"people":{"t1":"gab","t2":"ana"},"emails":{"gab":"x@example.com","ana":"X@example.com"}}"#,
        r#"{"people":{"t1":"gab"},"emails":{"gab":"not-an-email"}}"#,
    ] {
        assert!(Tokens::parse(bad).is_err(), "{bad}");
    }
}
