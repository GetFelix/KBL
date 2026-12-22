//! Architecture files ingest reads: the tracker parses them, keeps one tree
//! per repo in place of the last, and a person reads the list or one tree.

use kbl_core::org::Role;
use kbl_core::work::Target;
use kbl_core::work::{
    ArchitectureReason, FORMAT_V30, FORMAT_V31, FORMAT_V54, FORMAT_V58, FORMAT_V59,
};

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
        json!({ "repos": [{ "repo": "o/r", "source": "github", "commit": C1, "problems": 0, "violations": 0 }] })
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
    let closed = crate::tracker::Shut::new(std::sync::Arc::new(closed), None);
    let shut = t
        .ingest_architecture_put(Some("github"), Some(&closed), "o/r", C1, ok)
        .await;
    assert_eq!(why(shut.unwrap_err()), "not_wanted");
}

fn station(reason: ArchitectureReason, commit: Option<&str>) -> WorkRecord {
    WorkRecord::ArchitectureRequested {
        target: kbl_core::work::Target {
            source: "github".into(),
            repo: "o/r".into(),
        },
        reason,
        commit: commit.map(str::to_owned),
    }
}

#[tokio::test]
async fn ingest_asks_the_station_for_a_draft_and_a_person_for_a_review() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V54 })
        .await
        .unwrap();
    // Ingest never asks for a person's review, and a worker tied to one
    // source never asks for another's repo.
    let e = t
        .ingest_record(key("ingest-gh"), station(ArchitectureReason::Asked, None))
        .await
        .unwrap_err();
    assert_eq!(why(e), "not_allowed");
    let e = t
        .ingest_record_in(
            key("ingest-gl"),
            Some("gitlab"),
            station(ArchitectureReason::Missing, Some(C1)),
        )
        .await
        .unwrap_err();
    assert_eq!(why(e), "wrong_source");
    // Nor for a repo the team has no work in.
    let mut elsewhere = station(ArchitectureReason::Missing, Some(C1));
    if let WorkRecord::ArchitectureRequested { target, .. } = &mut elsewhere {
        target.repo = "o/other".into();
    }
    let e = t
        .ingest_record(key("ingest-gh"), elsewhere)
        .await
        .unwrap_err();
    assert_eq!(why(e), "not_wanted");
    assert_eq!(
        t.architecture_read(Some("o/r")).await.unwrap()["station"],
        Value::Null
    );

    t.ingest_record(
        key("ingest-gh"),
        station(ArchitectureReason::Missing, Some(C1)),
    )
    .await
    .unwrap();
    let e = t
        .ingest_record(
            key("ingest-gh"),
            station(ArchitectureReason::Missing, Some(C2)),
        )
        .await
        .unwrap_err();
    assert_eq!(why(e), "duplicate");
    let one = t.architecture_read(Some("o/r")).await.unwrap();
    let s = &one["station"];
    assert_eq!(s["source"], "github");
    assert_eq!(s["every_days"], 7);
    assert_eq!(s["off"], false);
    assert_eq!(s["open"]["reason"], "missing");
    assert_eq!(s["open"]["title"], "Draft the architecture files for o/r");
    assert_eq!(s["last_commit"], C1);
    assert!(s["next_sweep_ms"].as_u64().is_some());

    // The agent that claims it reads the repo, the reason and its purpose.
    let got = t.next_for(&agent("w1"), Duration::ZERO, &[]).await.unwrap();
    assert_eq!(got["item"]["architecture"]["reason"], "missing", "{got}");
    assert_eq!(got["item"]["architecture"]["target"]["repo"], "o/r");
    assert!(
        got["item"]["purpose"]
            .as_str()
            .unwrap()
            .contains("kbl-tool arch draft")
    );
    let pass = ItemId::new(got["item"]["id"].as_str().unwrap()).unwrap();
    t.complete(&agent("w1"), &pass, None, Vec::new())
        .await
        .unwrap();

    // A person's ask opens a review now that the draft closed.
    t.person_record(key("gab"), station(ArchitectureReason::Asked, None))
        .await
        .unwrap();
    let s = &t.architecture_read(Some("o/r")).await.unwrap()["station"];
    assert_eq!(s["open"]["reason"], "asked");
    assert_eq!(s["last"]["closed"], true);
}

#[tokio::test]
async fn from_format_58_a_changed_tree_goes_on_the_log_with_what_changed() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    // Below 58 nothing goes on the log.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C1, files(&[("kbl.yaml", TOP)]))
        .await
        .unwrap();
    assert_eq!(put["history"], "off");
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V58 })
        .await
        .unwrap();
    let changed = |fake: &Fake| {
        fake.kinds()
            .iter()
            .filter(|k| *k == "architecture_changed")
            .count()
    };

    // The first read at 58 starts the history from nothing.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C1, files(&[("kbl.yaml", TOP)]))
        .await
        .unwrap();
    assert_eq!(put["history"], "recorded");
    assert_eq!(changed(&fake), 1);
    let one = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(one["history"]["count"], 1);
    assert_eq!(one["history"]["last"]["counts"]["added"], 2);

    // The same tree at a newer commit is no change.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C2, files(&[("kbl.yaml", TOP)]))
        .await
        .unwrap();
    assert_eq!(put["history"], "unchanged");
    assert_eq!(changed(&fake), 1);

    // A new part is one added, and the read names it.
    let more = format!("{TOP}  - kind: container\n    id: app\n    name: app\n    path: app/\n");
    let put = t
        .ingest_architecture_put(
            Some("github"),
            None,
            "o/r",
            C2,
            files(&[("kbl.yaml", &more)]),
        )
        .await
        .unwrap();
    assert_eq!(put["history"], "recorded");
    let h = t
        .architecture_history_read("o/r", None, None, None)
        .await
        .unwrap();
    assert_eq!(h["count"], 2);
    assert_eq!(h["changes"][0]["commit"], C2, "newest first: {h}");
    assert_eq!(h["changes"][0]["counts"]["added"], 1);
    assert_eq!(h["changes"][1]["commit"], C1);
    assert_eq!(h["more"], false);
    let at = h["changes"][0]["at"].as_u64().unwrap();
    let one = t
        .architecture_history_read("o/r", None, None, Some(at))
        .await
        .unwrap();
    assert_eq!(one["delta"]["added"][0]["id"], "app", "{one}");

    // A page of one says there is more, and `before` reads on.
    let page = t
        .architecture_history_read("o/r", None, Some(1), None)
        .await
        .unwrap();
    assert_eq!(page["changes"].as_array().unwrap().len(), 1);
    assert_eq!(page["more"], true);
    let next = t
        .architecture_history_read("o/r", Some(at), Some(1), None)
        .await
        .unwrap();
    assert_eq!(next["changes"][0]["commit"], C1);
    assert_eq!(next["more"], false);
    assert_eq!(
        why(t
            .architecture_history_read("o/r", None, None, Some(at + 1))
            .await
            .unwrap_err()),
        "no_such_change"
    );

    // Files gone: the change removes everything, and the history stays.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C2, vec![])
        .await
        .unwrap();
    assert_eq!(put["history"], "recorded");
    let h = t
        .architecture_history_read("o/r", None, None, None)
        .await
        .unwrap();
    assert_eq!(h["count"], 3);
    assert_eq!(h["changes"][0]["counts"]["removed"], 3);
    assert_eq!(h["digest"], Value::Null);

    // A repo with no history reads as none.
    let none = t
        .architecture_history_read("o/other", None, None, None)
        .await
        .unwrap();
    assert_eq!(none["count"], 0);
}

fn commit(c: &str, ms: u64, f: &[(&str, &str)]) -> crate::tracker::BackfillCommit {
    crate::tracker::BackfillCommit {
        commit: c.to_owned(),
        committed_ms: ms,
        files: files(f),
    }
}

#[tokio::test]
async fn a_person_backfills_a_repo_from_its_git_history_before_ingest_reads_it() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let felix = Target {
        source: "github".into(),
        repo: "o/r".into(),
    };
    let more = format!("{TOP}  - kind: container\n    id: app\n    name: app\n    path: app/\n");
    const C0: &str = "0000000000000000000000000000000000000000";
    const C3: &str = "3333333333333333333333333333333333333333";
    let history = || {
        vec![
            commit(C0, 1_000, &[]),
            commit(C1, 2_000, &[("kbl.yaml", TOP)]),
            commit(C2, 3_000, &[("kbl.yaml", TOP)]),
            commit(C3, 4_000, &[("kbl.yaml", &more)]),
        ]
    };
    // Below 59 it is refused before anything is read.
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V58 })
        .await
        .unwrap();
    let e = t
        .architecture_backfill(key("gab"), &felix, history())
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Format(_)), "{e}");
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V59 })
        .await
        .unwrap();
    // A repo no item is in is not taken.
    let other = Target {
        source: "github".into(),
        repo: "o/other".into(),
    };
    assert_eq!(
        why(t
            .architecture_backfill(key("gab"), &other, history())
            .await
            .unwrap_err()),
        "not_wanted"
    );

    // A commit with no files before the first, and one that changed nothing,
    // write nothing.
    let got = t
        .architecture_backfill(key("gab"), &felix, history())
        .await
        .unwrap();
    assert_eq!(
        (got["written"].as_u64(), got["unchanged"].as_u64()),
        (Some(2), Some(2)),
        "{got}"
    );
    let h = t
        .architecture_history_read("o/r", None, None, None)
        .await
        .unwrap();
    assert_eq!(h["count"], 2);
    assert_eq!(h["changes"][0]["commit"], C3);
    assert_eq!(h["changes"][0]["backfill"], true);
    assert_eq!(h["changes"][0]["committed_ms"], 4_000);
    assert_eq!(h["changes"][1]["counts"]["added"], 2);

    // Sent again, it picks up where it ended and writes nothing new.
    let again = t
        .architecture_backfill(key("gab"), &felix, history())
        .await
        .unwrap();
    assert_eq!(
        (again["written"].as_u64(), again["already"].as_u64()),
        (Some(0), Some(4)),
        "{again}"
    );

    // Ingest's first read goes on from the backfilled tree.
    let put = t
        .ingest_architecture_put(Some("github"), None, "o/r", C3, files(&[("kbl.yaml", TOP)]))
        .await
        .unwrap();
    assert_eq!(put["history"], "recorded");
    let h = t
        .architecture_history_read("o/r", None, None, None)
        .await
        .unwrap();
    assert_eq!(h["changes"][0]["counts"]["removed"], 1, "{h}");
    // After it, no more backfill.
    assert_eq!(
        why(t
            .architecture_backfill(key("gab"), &felix, history())
            .await
            .unwrap_err()),
        "history_started"
    );
}

#[tokio::test]
async fn a_backfill_is_bounded_before_anything_is_read() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let felix = Target {
        source: "github".into(),
        repo: "o/r".into(),
    };
    let many: Vec<_> = (0..=crate::tracker::architecture::MAX_BACKFILL_COMMITS)
        .map(|_| commit(C1, 1, &[]))
        .collect();
    assert_eq!(
        why(t
            .architecture_backfill(key("gab"), &felix, many)
            .await
            .unwrap_err()),
        "too_many_commits"
    );
    assert_eq!(
        why(t
            .architecture_backfill(key("gab"), &felix, vec![commit("main", 1, &[])])
            .await
            .unwrap_err()),
        "bad_commit"
    );
    assert_eq!(
        why(t
            .architecture_backfill(
                key("gab"),
                &felix,
                vec![commit(C1, 1, &[("../x.yaml", TOP)])]
            )
            .await
            .unwrap_err()),
        "bad_path"
    );
}

const HUB: &str = "format: kbl-architecture/1
name: Felix
elements:
  - kind: container
    id: lib
    name: lib
    path: lib/
    elements:
      - kind: component
        id: hub
        name: Hub
        path: lib/hub.rs
        about: Where everything meets.
        uses:
          - to: lib/store
      - kind: component
        id: store
        name: Store
        path: lib/store.rs
";

#[tokio::test]
async fn the_holder_reads_the_part_of_the_map_its_work_is_in() {
    let fake = Fake::default();
    let t = start(&fake).await;
    seed_in_felix(&t, "a1").await;
    seed_in_felix(&t, "a2").await;
    t.person_record(
        key("gab"),
        WorkRecord::Context {
            item: item("a1"),
            entry: key("files"),
            text: Content::Text("lib/hub.rs\n".into()),
        },
    )
    .await
    .unwrap();
    // Before the repo has a map, neither the claim nor the context says anything.
    let got = t.next_for(&agent("w1"), Duration::ZERO, &[]).await.unwrap();
    assert_eq!(got["item"]["id"], "a1", "{got}");
    assert!(got["item"].get("parts").is_none());
    let ctx = t.context_read(&agent("w1"), &item("a1")).await.unwrap();
    assert!(ctx.get("architecture").is_none());

    t.ingest_architecture_put(
        Some("github"),
        None,
        "GetFelix/felix",
        C1,
        files(&[("felix.yaml", HUB)]),
    )
    .await
    .unwrap();
    let ctx = t.context_read(&agent("w1"), &item("a1")).await.unwrap();
    let a = &ctx["architecture"];
    assert_eq!(a["source"], "repo");
    assert_eq!(a["commit"], C1);
    assert_eq!(a["spots"][0]["element"], "lib/hub", "{a}");
    assert_eq!(a["elements"][0]["about"], "Where everything meets.");
    assert_eq!(a["elements"][0]["uses"][0]["other"], "lib/store");
    assert_eq!(a["elements"][1]["id"], "lib");
    assert_eq!(a["elements"][2]["role"], "neighbour");

    // The next claim names the parts in its purpose.
    let got = t.next_for(&agent("w2"), Duration::ZERO, &[]).await.unwrap();
    assert_eq!(got["item"]["id"], "a2", "{got}");
    // a2 says nothing about its files, so it sits nowhere.
    assert!(got["item"].get("parts").is_none() || got["item"]["parts"] == json!([]));
    let ctx = t.context_read(&agent("w2"), &item("a2")).await.unwrap();
    assert_eq!(ctx["architecture"]["unplaced"]["why"], "undeclared");
    t.release(&agent("w1"), &item("a1"), None, None, None, Vec::new())
        .await
        .unwrap();
    let got = t.next_for(&agent("w3"), Duration::ZERO, &[]).await.unwrap();
    assert_eq!(got["item"]["id"], "a1", "{got}");
    assert_eq!(
        got["item"]["parts"],
        json!([{ "id": "lib/hub", "name": "Hub" }])
    );
    let purpose = got["item"]["purpose"].as_str().unwrap();
    // A fix has no purpose line of its own, so the parts are all of it.
    assert_eq!(
        purpose,
        "You are working in lib/hub (Hub) on the repo's architecture map; work_context has the slice."
    );
}

#[tokio::test]
async fn the_list_counts_the_uses_a_rule_forbids() {
    let fake = Fake::default();
    let t = with_repo(&fake).await;
    let ruled = "format: kbl-architecture/1
name: Retention
rules:
  - deny: core
    uses: app
elements:
  - kind: container
    id: core
    name: core
    path: core/
    uses: [app]
  - kind: container
    id: app
    name: app
    path: app/
";
    t.ingest_architecture_put(
        Some("github"),
        None,
        "o/r",
        C1,
        files(&[("kbl.yaml", ruled)]),
    )
    .await
    .unwrap();
    let list = t.architecture_read(None).await.unwrap();
    assert_eq!(list["repos"][0]["violations"], 1);
    let one = t.architecture_read(Some("o/r")).await.unwrap();
    assert_eq!(one["violations"], 1);
    assert_eq!(one["tree"]["rules"][0]["deny"], json!(["core"]));
}
