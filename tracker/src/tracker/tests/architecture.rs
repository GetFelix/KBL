//! Architecture files ingest reads: the tracker parses them, keeps one tree
//! per repo in place of the last, and a person reads the list or one tree.

use kbl_core::org::Role;
use kbl_core::work::{FORMAT_V30, FORMAT_V31};

use super::*;
use crate::tracker::features::NewFeature;

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

const TOP: &str = "format: kbl-architecture/1
name: Retention
elements:
  - kind: container
    id: core
    name: core
    path: core/
";

/// A log with a feature in `github` `o/r`, so the repo is one with work.
async fn with_repo(fake: &Fake) -> Tracker<Fake> {
    let t = start(fake).await;
    for to in [FORMAT_V30, FORMAT_V31] {
        t.person_record(key("gab"), WorkRecord::FormatRaised { to })
            .await
            .unwrap();
    }
    let new = NewFeature {
        title: "Retention windows".into(),
        source: "github".into(),
        repo: "o/r".into(),
        owner: key("ana"),
        upstream: None,
        items: None,
        max_depth: None,
    };
    t.feature_create(key("gab"), Role::Triager, new)
        .await
        .unwrap();
    t
}

fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
        .collect()
}

fn why(e: Error) -> String {
    match e {
        Error::Refused { why } => why,
        e => panic!("unexpected {e}"),
    }
}

#[tokio::test]
async fn a_read_replaces_the_last_and_a_person_reads_the_tree() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let records = fake.kinds().len();
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C1, files(&[("kbl.yaml", TOP)]))
        .await
        .unwrap();
    assert_eq!(put["elements"], 2);
    assert_eq!(put["problems"], 0);
    // Nothing goes on the log.
    assert_eq!(fake.kinds().len(), records);

    let list = t.architecture_read(None).await.unwrap();
    assert_eq!(
        list,
        json!({ "repos": [{ "repo": "o/r", "source": "github", "commit": C1, "problems": 0 }] })
    );
    let one = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(one["commit"], C1);
    // The source says where the map can link to the code.
    assert_eq!(one["source"], "github");
    assert_eq!(one["tree"]["elements"][1]["id"], "core");
    assert_eq!(one["problems"], json!([]));

    // A newer read with a mistake replaces it, and says what is wrong.
    let broken = format!("{TOP}  - kind: gadget\n    name: x\n");
    t.ingest_architecture_put(
        Some("github"),
        None,
        "o/r",
        C2,
        files(&[("kbl.yaml", &broken)]),
    )
    .await
    .unwrap();
    let one = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(one["commit"], C2);
    assert_eq!(one["tree"]["elements"][1]["id"], "core");
    assert_eq!(one["problems"][0]["file"], "kbl.yaml");
    assert_eq!(one["problem_count"], 1);

    // No files: the repo has none now.
    t.ingest_architecture_put(Some("github"), None, "o/r", C2, vec![])
        .await
        .unwrap();
    assert_eq!(
        t.architecture_read(None).await.unwrap(),
        json!({ "repos": [] })
    );
    let gone = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(gone["tree"], Value::Null);
}

#[tokio::test]
async fn only_a_repo_with_work_and_plain_files_are_taken() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let put = |source: &'static str, repo: &'static str, commit: &'static str, f| {
        t.ingest_architecture_put(Some(source), None, repo, commit, f)
    };
    let ok = files(&[("kbl.yaml", TOP)]);
    assert_eq!(
        why(put("github", "someone/else", C1, ok.clone())
            .await
            .unwrap_err()),
        "not_wanted"
    );
    assert_eq!(
        why(put("gitlab", "o/r", C1, ok.clone()).await.unwrap_err()),
        "not_wanted"
    );
    assert_eq!(
        why(put("github", "o/r", "main", ok.clone()).await.unwrap_err()),
        "bad_commit"
    );
    let outside = files(&[("../secrets.yaml", TOP)]);
    assert_eq!(
        why(put("github", "o/r", C1, outside).await.unwrap_err()),
        "bad_path"
    );
    let big = "#".repeat(kbl_core::architecture::MAX_TOTAL_BYTES / 2 + 1);
    let two = files(&[("a.yaml", &big), ("b.yaml", &big)]);
    assert_eq!(
        why(put("github", "o/r", C1, two).await.unwrap_err()),
        "too_large"
    );
    let closed = std::collections::BTreeSet::from(["github:o/r".to_owned()]);
    let shut = t
        .ingest_architecture_put(Some("github"), Some(&closed), "o/r", C1, ok)
        .await;
    assert_eq!(why(shut.unwrap_err()), "not_wanted");
}
