//! Asking on the upstream issue: a rule with `ask_on_issue` gets one comment
//! per wait on a person, and no other rule gets any.

use super::*;
use crate::github::Req;

fn asking_rule() -> Value {
    let mut rule = admit_rule();
    rule["ask_on_issue"] = json!(true);
    rule
}

fn comments(rig: &Rig) -> Vec<String> {
    rig.gh
        .sent()
        .into_iter()
        .filter(|r: &Req| r.method == "POST" && r.url.ends_with("/issues/812/comments"))
        .filter_map(|r| r.body?["body"].as_str().map(str::to_owned))
        .collect()
}

/// An imported issue whose agent asked a question.
async fn asked(rule: Value, question: &str) -> (Rig, Ingest<Github<Script>, Fake>) {
    let rig = rig_at(kbl_core::work::FORMAT);
    let ingest = rig.ingest(json!([rule]));
    rig.gh.on("GET", "/issues/812/comments", ok(json!([])));
    rig.gh.on(
        "POST",
        "/issues/812/comments",
        Res {
            status: 201,
            headers: Default::default(),
            body: json!({ "html_url": "https://github.com/GetFelix/felix/issues/812#c" }),
        },
    );
    rig.list(vec![issue(812, |_| {})]);
    ingest.poll(false).await.unwrap();
    let item = rig.hold(UP, None);
    rig.tracker.agent(
        "w1",
        WorkRecord::Question {
            item,
            attempt: 1,
            text: kbl_core::content::Content::Text(question.into()),
            options: vec!["lru".into(), "ttl".into()],
            default: None,
            cost_micros: 0,
            usage: Vec::new(),
            floor_micros: 0,
        },
    );
    (rig, ingest)
}

#[tokio::test]
async fn a_question_is_asked_on_the_issue_once() {
    let (rig, ingest) = asked(asking_rule(), "Which cache, @octocat?").await;
    ingest.poll(false).await.unwrap();
    ingest.poll(false).await.unwrap();
    let sent = comments(&rig);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("needs an answer"), "{}", sent[0]);
    assert!(sent[0].contains("- lru\n- ttl"), "{}", sent[0]);
    assert!(sent[0].contains("Answer in KBL"), "{}", sent[0]);
    assert!(sent[0].ends_with("-->"), "{}", sent[0]);
}

#[tokio::test]
async fn a_rule_without_ask_on_issue_says_nothing() {
    let (rig, ingest) = asked(admit_rule(), "Which cache?").await;
    ingest.poll(false).await.unwrap();
    assert!(comments(&rig).is_empty());
}

#[tokio::test]
async fn the_question_cannot_close_its_own_fence() {
    let (rig, ingest) = asked(asking_rule(), "```\n@octocat\n````").await;
    ingest.poll(false).await.unwrap();
    let sent = comments(&rig);
    assert!(sent[0].contains("`````text\n"), "{}", sent[0]);
    assert!(sent[0].contains("\n`````\n"), "{}", sent[0]);
}
