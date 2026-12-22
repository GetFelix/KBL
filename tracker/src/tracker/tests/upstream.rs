//! What the ingest token may write on a feature: an upstream proposal, a spec
//! copy and a changed-source note, and no ruling (docs/design/feature-spaces.md#upstream).

use std::collections::BTreeSet;

use kbl_core::artifact::ArtifactId;
use kbl_core::org::Role;
use kbl_core::work::{FORMAT_V30, Source, SourceChange};

use super::*;
use crate::tracker::features::{FeatureAct, NewFeature};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

/// A format 30 tracker with feature `f` on `github` / `o/r`, upstream issue `o/r#9`.
async fn featured(fake: &Fake) -> (Tracker<Fake>, ItemId) {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V30 })
        .await
        .unwrap();
    let new = NewFeature {
        title: "Retention windows".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: Some("o/r#9".into()),
        items: None,
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    let id = ItemId::new(made["item"].as_str().unwrap()).unwrap();
    (t, id)
}

fn upstream(comment: &str, body: &str) -> Source {
    Source::Upstream {
        source: "github".into(),
        repo: "o/r".into(),
        issue: "o/r#9".into(),
        comment: comment.into(),
        author: "lee".into(),
        url: format!("https://github.com/o/r/issues/9#issuecomment-{comment}"),
        digest: ArtifactId::of(body.as_bytes()).as_str().to_owned(),
        marked_by: "ana".into(),
    }
}

fn proposal(f: &ItemId, comment: &str, text: &str, source: Option<Source>) -> WorkRecord {
    WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: f.clone(),
        // Ingest does not number its proposals; the tracker does.
        p: 0,
        title: "Keep windows per stream".into(),
        text: text.into(),
        source: source.or_else(|| Some(upstream(comment, text))),
    }
}

fn refusal(e: Result<Value, Error>) -> String {
    match e {
        Err(Error::Refused { why }) => why,
        Err(e) => format!("{e}"),
        Ok(v) => panic!("accepted: {v}"),
    }
}

#[tokio::test]
async fn the_tracker_numbers_an_upstream_proposal_and_cuts_secrets_from_it() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let text = format!("Use the key {token} per stream");
    t.ingest_record(key("ingest-gh"), proposal(&f, "7", &text, None))
        .await
        .unwrap();
    t.ingest_record(key("ingest-gh"), proposal(&f, "8", "second", None))
        .await
        .unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["proposals"][0]["p"], 1);
    assert_eq!(page["proposals"][1]["p"], 2);
    assert_eq!(page["proposals"][0]["by"], "ingest-gh");
    assert_eq!(page["proposals"][0]["source"]["kind"], "upstream");
    assert!(
        !page["proposals"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ghp_")
    );
    // Nothing was committed.
    assert_eq!(page["rulings"], json!([]));
    // The same comment again is not a second proposal.
    let again = t
        .ingest_record(key("ingest-gh"), proposal(&f, "7", &text, None))
        .await;
    assert_eq!(refusal(again), "duplicate");
}

#[tokio::test]
async fn ingest_writes_no_record_that_rules_or_closes() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    t.ingest_record(key("ingest-gh"), proposal(&f, "7", "x", None))
        .await
        .unwrap();
    let before = fake.kinds().len();
    let attempts = [
        WorkRecord::RulingCommitted {
            edges: Vec::new(),
            item: f.clone(),
            n: 1,
            title: "D1".into(),
            text: "ruling".into(),
            supersedes: None,
            from_proposal: None,
            expected_version: 1,
            affects: vec![],
        },
        WorkRecord::ProposalAccepted {
            item: f.clone(),
            p: 1,
            ruling: 1,
        },
        WorkRecord::ProposalRejected {
            item: f.clone(),
            p: 1,
            reason: "no".into(),
        },
        WorkRecord::SpecPublished {
            item: f.clone(),
            commit: COMMIT.into(),
            covers: vec![],
            resplit: false,
        },
        WorkRecord::FeatureClosed {
            item: f.clone(),
            reason: "done".into(),
        },
        WorkRecord::ThreadEntry {
            item: f.clone(),
            n: 1,
            entry_kind: kbl_core::work::ThreadKind::Comment,
            text: "hi".into(),
            reply_to: None,
            source: None,
        },
    ];
    for rec in attempts {
        let kind = rec.kind();
        let e = t.ingest_record(key("ingest-gh"), rec).await;
        assert_eq!(refusal(e), "not_allowed", "{kind}");
    }
    assert_eq!(fake.kinds().len(), before);
}

#[tokio::test]
async fn ingest_cannot_speak_as_an_agent_or_a_person() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let agent = Source::Agent {
        agent: key("w1"),
        item: f.clone(),
        attempt: 1,
    };
    let e = t
        .ingest_record(key("ingest-gh"), proposal(&f, "7", "x", Some(agent)))
        .await;
    assert_eq!(refusal(e), "not_allowed");
    let none = WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: f.clone(),
        p: 0,
        title: "t".into(),
        text: "x".into(),
        source: None,
    };
    let e = t.ingest_record(key("ingest-gh"), none).await;
    assert_eq!(refusal(e), "not_allowed");
}

#[tokio::test]
async fn a_worker_tied_to_another_source_or_a_closed_repo_writes_nothing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let rec = proposal(&f, "7", "x", None);
    let e = t
        .ingest_record_in(key("ingest-jira"), Some("jira"), rec.clone())
        .await;
    assert_eq!(refusal(e), "wrong_source");
    let closed = BTreeSet::from(["github:o/r".to_owned()]);
    let closed = crate::tracker::Shut::new(std::sync::Arc::new(closed), None);
    let e = t
        .ingest_record_checked(key("ingest-gh"), Some("github"), rec.clone(), Some(&closed))
        .await;
    assert_eq!(refusal(e), "source_closed");
    // A proposal for an item that is no feature is refused before the fold.
    let stray = proposal(&ItemId::new("nope").unwrap(), "7", "x", None);
    let e = t.ingest_record(key("ingest-gh"), stray).await;
    assert_eq!(refusal(e), "not_a_feature");
    t.ingest_record_in(key("ingest-gh"), Some("github"), rec)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_oversized_upstream_field_is_refused_before_the_fold() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let mut src = upstream("7", "x");
    if let Source::Upstream { author, .. } = &mut src {
        *author = "a".repeat(10_000);
    }
    let e = t
        .ingest_record(key("ingest-gh"), proposal(&f, "7", "x", Some(src)))
        .await;
    assert!(matches!(e, Err(Error::Invalid(_))), "{e:?}");
}

#[tokio::test]
async fn a_closed_feature_drops_upstream_proposals_and_listing() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    t.feature_act(
        key("ana"),
        Role::Reviewer,
        None,
        &f,
        FeatureAct::Close {
            reason: "shipped".into(),
        },
    )
    .await
    .unwrap();
    let e = t
        .ingest_record(key("ingest-gh"), proposal(&f, "7", "x", None))
        .await;
    assert_eq!(refusal(e), "feature_closed");
    let listed = t
        .ingest_features(Some("github"), None, &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(listed["features"], json!([]));
}

#[tokio::test]
async fn a_spec_copy_must_be_one_ingest_stored_and_names_a_published_commit() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    t.feature_act(
        key("ana"),
        Role::OrgAdmin,
        None,
        &f,
        FeatureAct::LinkSpec {
            repo: "o/r".into(),
            path: "docs/spec.md".into(),
        },
    )
    .await
    .unwrap();
    t.feature_act(
        key("ana"),
        Role::OrgAdmin,
        None,
        &f,
        FeatureAct::Publish {
            commit: COMMIT.into(),
            covers: vec![],
            resplit: false,
        },
    )
    .await
    .unwrap();
    let digest = ArtifactId::of(b"the spec").as_str().to_owned();
    let rec = WorkRecord::SpecFetched {
        item: f.clone(),
        commit: COMMIT.into(),
        digest: digest.clone(),
    };
    // Named but never stored: the page would point at nothing.
    let e = t.ingest_record(key("ingest-gh"), rec.clone()).await;
    assert_eq!(refusal(e), "no_such_copy");
    let stored = t.ingest_spec_put("the spec", None).await.unwrap();
    assert_eq!(stored["digest"], json!(digest));
    // Twice stores once.
    t.ingest_spec_put("the spec", None).await.unwrap();
    // The listing asks for the commit until a copy is recorded.
    let listed = t
        .ingest_features(Some("github"), None, &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(listed["features"][0]["unfetched"], json!([COMMIT]));
    assert_eq!(
        listed["features"][0]["spec"],
        json!({"repo": "o/r", "path": "docs/spec.md"})
    );
    t.ingest_record(key("ingest-gh"), rec).await.unwrap();
    let page = t.feature_get(&f).await.unwrap();
    assert_eq!(page["published"][0]["digest"], json!(digest));
    let listed = t
        .ingest_features(Some("github"), None, &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(listed["features"][0]["unfetched"], json!([]));
    // A commit nobody published.
    let other = WorkRecord::SpecFetched {
        item: f,
        commit: "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4".into(),
        digest,
    };
    let e = t.ingest_record(key("ingest-gh"), other).await;
    assert_eq!(refusal(e), "bad_spec");
}

#[tokio::test]
async fn the_page_reads_a_stored_copy_of_a_published_commit_and_nothing_else() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let act = |act: FeatureAct| t.feature_act(key("ana"), Role::OrgAdmin, None, &f, act);
    act(FeatureAct::LinkSpec {
        repo: "o/r".into(),
        path: "docs/spec.md".into(),
    })
    .await
    .unwrap();
    act(FeatureAct::Publish {
        commit: COMMIT.into(),
        covers: vec![],
        resplit: false,
    })
    .await
    .unwrap();
    // Published, not yet copied.
    assert_eq!(refusal(t.feature_spec_copy(&f, COMMIT).await), "no_copy");
    let stored = t
        .ingest_spec_put("# Spec\n<!-- kbl: D1 -->\n", None)
        .await
        .unwrap();
    let digest = stored["digest"].as_str().unwrap().to_owned();
    let rec = WorkRecord::SpecFetched {
        item: f.clone(),
        commit: COMMIT.into(),
        digest: digest.clone(),
    };
    t.ingest_record(key("ingest-gh"), rec).await.unwrap();
    let got = t.feature_spec_copy(&f, COMMIT).await.unwrap();
    assert_eq!(got["text"], "# Spec\n<!-- kbl: D1 -->\n");
    assert_eq!(got["digest"], json!(digest));
    // A commit the feature never published, and a feature that is not one.
    let other = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";
    assert_eq!(
        refusal(t.feature_spec_copy(&f, other).await),
        "unknown_commit"
    );
    assert_eq!(
        refusal(
            t.feature_spec_copy(&ItemId::new("nope").unwrap(), COMMIT)
                .await
        ),
        "not_a_feature"
    );
}

#[tokio::test]
async fn a_spec_copy_over_the_cap_is_not_stored() {
    let fake = Fake::default();
    let (t, _) = featured(&fake).await;
    let big = "x".repeat(kbl_core::work::MAX_SPEC_BYTES + 1);
    let e = t.ingest_spec_put(&big, None).await;
    assert_eq!(refusal(e), "too_big");
}

#[tokio::test]
async fn the_listing_shows_a_worker_its_own_source_and_what_it_read() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    t.ingest_record(key("ingest-gh"), proposal(&f, "7", "x", None))
        .await
        .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::ProposalSourceChanged {
            item: f.clone(),
            p: 1,
            change: SourceChange::Removed,
        },
    )
    .await
    .unwrap();
    let mine = t
        .ingest_features(Some("github"), None, &FeatureWant::default())
        .await
        .unwrap();
    let p = &mine["features"][0]["proposals"][0];
    assert_eq!(
        (
            p["comment"].clone(),
            p["open"].clone(),
            p["change"]["state"].clone()
        ),
        (json!("7"), json!(true), json!("removed"))
    );
    assert_eq!(mine["features"][0]["upstream"], "o/r#9");
    let theirs = t
        .ingest_features(Some("jira"), None, &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(theirs["features"], json!([]));
    let closed = BTreeSet::from(["github:o/r".to_owned()]);
    let closed = crate::tracker::Shut::new(std::sync::Arc::new(closed), None);
    let shut = t
        .ingest_features(Some("github"), Some(&closed), &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(shut["features"], json!([]));
}

#[tokio::test]
async fn a_spec_in_a_repo_the_team_closed_is_neither_listed_nor_recorded() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let admin = |act| t.feature_act(key("ana"), Role::OrgAdmin, None, &f, act);
    admin(FeatureAct::LinkSpec {
        repo: "o/specs".into(),
        path: "docs/spec.md".into(),
    })
    .await
    .unwrap();
    admin(FeatureAct::Publish {
        commit: COMMIT.into(),
        covers: vec![],
        resplit: false,
    })
    .await
    .unwrap();
    // The feature's own repo stays open; only the spec's is closed.
    let closed = BTreeSet::from(["github:o/specs".to_owned()]);
    let closed = crate::tracker::Shut::new(std::sync::Arc::new(closed), None);
    let listed = t
        .ingest_features(Some("github"), Some(&closed), &FeatureWant::default())
        .await
        .unwrap();
    assert_eq!(listed["features"][0]["spec"], Value::Null);
    let stored = t.ingest_spec_put("the spec", None).await.unwrap();
    let rec = WorkRecord::SpecFetched {
        item: f.clone(),
        commit: COMMIT.into(),
        digest: stored["digest"].as_str().unwrap().into(),
    };
    let e = t
        .ingest_record_checked(key("ingest-gh"), Some("github"), rec.clone(), Some(&closed))
        .await;
    assert_eq!(refusal(e), "source_closed");
    t.ingest_record_checked(key("ingest-gh"), Some("github"), rec, None)
        .await
        .unwrap();
}

/// A feature on `source` / `repo`, made by a person.
async fn another(t: &Tracker<Fake>, source: &str, repo: &str) -> ItemId {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let new = NewFeature {
        title: format!("Another {n}"),
        source: source.into(),
        repo: repo.into(),
        owner: key("ana"),
        upstream: None,
        items: None,
        max_depth: None,
    };
    let made = t
        .feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    ItemId::new(made["item"].as_str().unwrap()).unwrap()
}

fn listed_items(v: &Value) -> Vec<String> {
    let mut items: Vec<String> = v["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["item"].as_str().unwrap().to_owned())
        .collect();
    items.sort();
    items
}

fn repos(names: &[&str]) -> Option<BTreeSet<String>> {
    Some(names.iter().map(|n| (*n).to_owned()).collect())
}

#[tokio::test]
async fn the_listing_is_cut_to_the_workers_repos_before_it_is_limited() {
    let fake = Fake::default();
    let (t, mine) = featured(&fake).await;
    // Two other worker's features sort anywhere; with a limit of one they must not crowd mine out.
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(another(&t, "github", "o/other").await);
    }
    let want = FeatureWant {
        repos: repos(&["o/r"]),
        limit: 1,
        ..FeatureWant::default()
    };
    let listed = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    assert_eq!(listed_items(&listed), [mine.to_string()]);
    let want = FeatureWant {
        repos: repos(&["o/other"]),
        limit: 10,
        ..FeatureWant::default()
    };
    let listed = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    let mut expect: Vec<String> = others.iter().map(ToString::to_string).collect();
    expect.sort();
    assert_eq!(listed_items(&listed), expect);
}

#[tokio::test]
async fn an_untied_worker_is_not_starved_by_other_sources() {
    let fake = Fake::default();
    let (t, mine) = featured(&fake).await;
    for _ in 0..3 {
        another(&t, "jira", "o/r").await;
    }
    let want = FeatureWant {
        source: Some("github".into()),
        repos: repos(&["o/r"]),
        limit: 1,
        ..FeatureWant::default()
    };
    let listed = t.ingest_features(None, None, &want).await.unwrap();
    assert_eq!(listed_items(&listed), [mine.to_string()]);
}

#[tokio::test]
async fn the_listing_pages_after_a_cursor_and_wraps() {
    let fake = Fake::default();
    let (t, first) = featured(&fake).await;
    let mut all = vec![first.to_string()];
    for _ in 0..4 {
        all.push(another(&t, "github", "o/r").await.to_string());
    }
    all.sort();
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    // Two per page: three pages cover five features, wrapping back on the third.
    for _ in 0..3 {
        let want = FeatureWant {
            after: after.clone(),
            limit: 2,
            ..FeatureWant::default()
        };
        let page = t
            .ingest_features(Some("github"), None, &want)
            .await
            .unwrap();
        let items: Vec<String> = page["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["item"].as_str().unwrap().to_owned())
            .collect();
        after = items.last().cloned();
        seen.extend(items);
    }
    assert_eq!(seen[..5], all[..]);
    assert_eq!(seen[5], all[0]);
}

#[tokio::test]
async fn a_spec_copy_is_stored_only_while_a_published_commit_waits_for_one() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    // Nothing published: nothing to copy.
    let e = t.ingest_spec_put("the spec", None).await;
    assert_eq!(refusal(e), "not_wanted");
    let digest = ArtifactId::of(b"the spec").as_str().to_owned();
    t.feature_act(
        key("ana"),
        Role::OrgAdmin,
        None,
        &f,
        FeatureAct::LinkSpec {
            repo: "o/r".into(),
            path: "docs/spec.md".into(),
        },
    )
    .await
    .unwrap();
    t.feature_act(
        key("ana"),
        Role::OrgAdmin,
        None,
        &f,
        FeatureAct::Publish {
            commit: COMMIT.into(),
            covers: vec![],
            resplit: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        t.ingest_spec_put("the spec", None).await.unwrap()["digest"],
        json!(digest)
    );
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::SpecFetched {
            item: f,
            commit: COMMIT.into(),
            digest,
        },
    )
    .await
    .unwrap();
    // The commit has its copy: nothing waits again.
    let e = t.ingest_spec_put("other bytes", None).await;
    assert_eq!(refusal(e), "not_wanted");
}

fn commit_ruling(f: &ItemId, version: u64) -> FeatureAct {
    let _ = f;
    FeatureAct::Commit {
        edges: Vec::new(),
        title: "Keep windows per stream".into(),
        text: "Each stream has its own window.".into(),
        expected_version: version,
        supersedes: None,
        from_proposal: None,
        affects: vec![],
    }
}

async fn decider_commit(t: &Tracker<Fake>, f: &ItemId) {
    let v = t.feature_get(f).await.unwrap()["version"].as_u64().unwrap();
    t.feature_act(key("gab"), Role::Admin, None, f, commit_ruling(f, v))
        .await
        .unwrap();
}

fn posted(f: &ItemId, ruling: u32) -> WorkRecord {
    WorkRecord::WritebackPosted {
        item: f.clone(),
        ruling,
        url: "https://github.com/o/r/issues/9#issuecomment-1".into(),
    }
}

#[tokio::test]
async fn the_listing_offers_a_committed_ruling_once_until_it_is_settled() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let want = FeatureWant::default();
    let none = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    assert_eq!(none["features"][0]["writebacks"], json!([]));
    decider_commit(&t, &f).await;
    let q = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    let w = &q["features"][0]["writebacks"][0];
    assert_eq!(
        (
            w["ruling"].clone(),
            w["text"].clone(),
            w["committer"].clone()
        ),
        (
            json!(1),
            json!("Each stream has its own window."),
            json!("gab")
        )
    );
    t.ingest_record(key("ingest-gh"), posted(&f, 1))
        .await
        .unwrap();
    let after = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    assert_eq!(after["features"][0]["writebacks"], json!([]));
}

#[tokio::test]
async fn ingest_settles_a_write_back_but_never_retries_one_and_a_tied_worker_stays_in_its_source() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    decider_commit(&t, &f).await;
    let retry = WorkRecord::WritebackRetried {
        item: f.clone(),
        ruling: 1,
    };
    let e = t.ingest_record(key("ingest-gh"), retry).await;
    assert_eq!(refusal(e), "not_allowed");
    let e = t
        .ingest_record_in(key("ingest-jira"), Some("jira"), posted(&f, 1))
        .await;
    assert_eq!(refusal(e), "wrong_source");
    let closed = BTreeSet::from(["github:o/r".to_owned()]);
    let closed = crate::tracker::Shut::new(std::sync::Arc::new(closed), None);
    let e = t
        .ingest_record_checked(
            key("ingest-gh"),
            Some("github"),
            posted(&f, 1),
            Some(&closed),
        )
        .await;
    assert_eq!(refusal(e), "source_closed");
    // A failure reason is cut of secret shapes like any ingest text.
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let failed = WorkRecord::WritebackFailed {
        item: f.clone(),
        ruling: 1,
        why: format!("GitHub said {token}"),
    };
    t.ingest_record(key("ingest-gh"), failed).await.unwrap();
    let kept = fake
        .log()
        .into_iter()
        .find_map(|l| match l.record {
            WorkRecord::WritebackFailed { why, .. } => Some(why),
            _ => None,
        })
        .unwrap();
    assert!(!kept.contains(&token), "{kept}");
}

#[tokio::test]
async fn only_the_owner_or_an_admin_puts_a_failed_write_back_back() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    decider_commit(&t, &f).await;
    let failed = WorkRecord::WritebackFailed {
        item: f.clone(),
        ruling: 1,
        why: "GitHub answered 403".into(),
    };
    t.ingest_record(key("ingest-gh"), failed).await.unwrap();
    let retry = || FeatureAct::RetryWriteback { ruling: 1 };
    let e = t
        .feature_act(key("lee"), Role::Reviewer, None, &f, retry())
        .await;
    assert!(format!("{}", e.unwrap_err()).contains("owner_or_admin_required"));
    let queued = |v: &Value| v["features"][0]["writebacks"].as_array().unwrap().len();
    let want = FeatureWant::default();
    let listed = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    assert_eq!(queued(&listed), 0);
    t.feature_act(key("ana"), Role::Viewer, None, &f, retry())
        .await
        .unwrap();
    let listed = t
        .ingest_features(Some("github"), None, &want)
        .await
        .unwrap();
    assert_eq!(queued(&listed), 1);
}

#[tokio::test]
async fn the_listing_carries_the_mapped_accounts_and_the_commands_watermark() {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    t.person_record(
        key("ops"),
        WorkRecord::LoginMapped {
            source: "github".into(),
            user_id: 4242,
            login: "leegh".into(),
            person: key("lee"),
            proof: None,
        },
    )
    .await
    .unwrap();
    let read = |through: u64| WorkRecord::CommandsRead {
        item: f.clone(),
        through,
    };
    t.ingest_record(key("ingest-gh"), read(9_300))
        .await
        .unwrap();
    let got = t
        .ingest_features(Some("github"), None, &FeatureWant::default())
        .await
        .unwrap();
    let one = &got["features"][0];
    assert_eq!(one["mapped_users"], json!([4242]));
    assert_eq!(one["commands_through"], 9_300);
    // It only moves forward, and a person's token cannot write it.
    let back = t.ingest_record(key("ingest-gh"), read(9_299)).await;
    assert_eq!(refusal(back), "no_change");
    let by_person = t.person_record(key("gab"), read(9_400)).await;
    assert_eq!(refusal(by_person), "actor_not_allowed");
}

#[tokio::test]
async fn a_restart_on_a_log_with_features_proposals_rulings_and_upstream_records_serves_the_same_pages()
 {
    let fake = Fake::default();
    let (t, f) = featured(&fake).await;
    let closed = another(&t, "github", "o/r").await;
    let ana = |act| t.feature_act(key("ana"), Role::Reviewer, None, &f, act);
    ana(FeatureAct::LinkSpec {
        repo: "o/r".into(),
        path: "SPEC.md".into(),
    })
    .await
    .unwrap();
    // An upstream proposal that a decider accepts, one left open, and a rejected person's one.
    t.ingest_record(
        key("ingest-gh"),
        proposal(&f, "7", "Each stream has a window.", None),
    )
    .await
    .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        proposal(&f, "8", "Windows are global.", None),
    )
    .await
    .unwrap();
    let v = t.feature_get(&f).await.unwrap()["version"]
        .as_u64()
        .unwrap();
    ana(FeatureAct::Accept {
        edges: None,
        proposal: 1,
        expected_version: v,
        text: None,
        affects: vec![],
    })
    .await
    .unwrap();
    ana(FeatureAct::Propose {
        edges: Vec::new(),
        title: "No windows".into(),
        text: "Drop windows.".into(),
        section: None,
    })
    .await
    .unwrap();
    ana(FeatureAct::Reject {
        proposal: 3,
        reason: "no".into(),
    })
    .await
    .unwrap();
    ana(FeatureAct::Publish {
        commit: COMMIT.into(),
        covers: vec![1],
        resplit: false,
    })
    .await
    .unwrap();
    t.ingest_record(key("ingest-gh"), posted(&f, 1))
        .await
        .unwrap();
    t.feature_act(
        key("ana"),
        Role::Reviewer,
        None,
        &closed,
        FeatureAct::Close {
            reason: "shipped".into(),
        },
    )
    .await
    .unwrap();

    let pages = |t: &Tracker<Fake>| {
        let (f, closed) = (f.clone(), closed.clone());
        let t = t.clone();
        async move {
            let want = FeatureWant::default();
            (
                t.feature_get(&f).await.unwrap(),
                t.feature_get(&closed).await.unwrap(),
                t.ingest_features(Some("github"), None, &want)
                    .await
                    .unwrap(),
            )
        }
    };
    let before = pages(&t).await;
    assert_eq!(before.0["rulings"].as_array().unwrap().len(), 1);
    assert_eq!(before.0["proposals"].as_array().unwrap().len(), 3);
    assert_eq!(before.1["light"]["light"], "closed");
    let again = start(&fake).await;
    assert_eq!(pages(&again).await, before);
    // A second restart on the same log still folds to the same state.
    assert_eq!(pages(&start(&fake).await).await, before);
}
