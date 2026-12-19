//! A request's own architecture (format 61): ingest sends the files at its
//! head, and at its base when the tracker asks, and the tracker writes what
//! the request does to the structure; a person approves the links.

use kbl_core::architecture::Edge;
use kbl_core::work::FORMAT_V61;

use super::*;

const PR: &str = "GetFelix/felix#9";
const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

fn yaml(uses: &str) -> Vec<(String, String)> {
    let text = format!(
        "format: kbl-architecture/1
name: Felix
elements:
  - kind: container
    id: app
    name: app
    path: app/
    elements:
      - kind: component
        id: ui
        name: UI
        path: app/ui/
{uses}  - kind: container
    id: tracker
    name: tracker
    path: tracker/
    elements:
      - kind: component
        id: http
        name: HTTP
        path: tracker/http/
"
    );
    vec![("felix.yaml".to_owned(), text)]
}

fn why(e: Result<Value, Error>) -> String {
    match e {
        Err(Error::Refused { why }) => why,
        Err(e) => format!("{e}"),
        Ok(v) => panic!("accepted: {v}"),
    }
}

#[tokio::test]
async fn ingest_sends_a_request_s_files_and_a_person_approves_its_new_link() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    let head = yaml("        uses:\n          - tracker/http\n");
    let send = |pr: &'static str, base_files: Option<Vec<(String, String)>>| {
        t.ingest_architecture_request(
            Some("github"),
            None,
            "GetFelix/felix",
            pr,
            HEAD,
            BASE,
            head.clone(),
            base_files,
        )
    };
    // Below the format nothing is read.
    assert_eq!(why(send(PR, None).await), "format");
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V61 })
        .await
        .unwrap();
    // No tree at the base is known, so the tracker asks for its files.
    assert_eq!(why(send(PR, None).await), "need_base");
    assert_eq!(
        why(send("GetFelix/felix#10", Some(yaml(""))).await),
        "not_wanted"
    );
    let done = send(PR, Some(yaml(""))).await.unwrap();
    assert_eq!(done["edges_added"], 1, "{done}");
    assert!(fake.kinds().iter().any(|k| k == "pr_architecture"));
    // Sent again, it is the same read.
    send(PR, Some(yaml(""))).await.unwrap();
    assert_eq!(
        fake.kinds()
            .iter()
            .filter(|k| **k == "pr_architecture")
            .count(),
        1
    );
    let bad = t
        .ingest_architecture_request(
            Some("github"),
            None,
            "GetFelix/felix",
            PR,
            "main",
            BASE,
            head.clone(),
            None,
        )
        .await;
    assert_eq!(why(bad), "bad_commit");
    // The link waits on a person; an agent's approval is refused.
    let approve = WorkRecord::StructureApproved {
        item: item("a1"),
        edges: vec![Edge {
            from: "app/ui".into(),
            to: "tracker/http".into(),
        }],
        why: "The app calls the tracker's routes.".into(),
    };
    let read = t.item(&item("a1")).await.unwrap();
    assert_eq!(read["structure"]["edges"][0]["covered"], false, "{read}");
    t.person_record(key("gab"), approve).await.unwrap();
    let read = t.item(&item("a1")).await.unwrap();
    assert_eq!(read["structure"]["edges"][0]["from"], "app/ui", "{read}");
    assert_eq!(read["structure"]["edges"][0]["covered"], true, "{read}");
}
