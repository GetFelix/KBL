use std::sync::Mutex as StdMutex;

use super::*;

mod traces;

/// A tracker that answers from a script and remembers what it was asked.
#[derive(Clone, Default)]
struct Fake(Arc<StdMutex<Script>>);

#[derive(Default)]
struct Script {
    calls: Vec<(String, Value)>,
    extend: Option<&'static str>,
    complete: Option<&'static str>,
}

impl Fake {
    fn calls(&self, path: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .count()
    }

    fn bodies(&self, path: &str) -> Vec<Value> {
        let s = self.0.lock().unwrap();
        s.calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
            .collect()
    }
}

impl TrackerApi for Fake {
    async fn call(&self, path: &str, body: Value) -> Result<Value, CallError> {
        let mut s = self.0.lock().unwrap();
        s.calls.push((path.to_owned(), body));
        match path {
            "/v1/work/next" => Ok(
                json!({ "claimed": true, "item": { "id": "a1", "work": "fix" }, "attempt": 1, "offset": 7 }),
            ),
            "/v1/work/extend" => match s.extend {
                Some("lost") => Err(CallError::Lost("lapsed".into())),
                Some("over_budget") => Err(CallError::OverBudget("refused: over_budget".into())),
                Some("down") => Err(CallError::Down("no tracker".into())),
                _ => Ok(json!({ "item": "a1" })),
            },
            _ => match s.complete {
                Some("down") => Err(CallError::Down("no answer".into())),
                Some("refused") => Err(CallError::Refused("open_children".into())),
                Some("held") => Ok(json!({ "item": "r1", "status": "waiting", "claim": "held" })),
                _ => Ok(json!({ "item": "a1", "status": "done" })),
            },
        }
    }

    async fn get(&self, _path: &str) -> Result<Value, CallError> {
        Err(CallError::Refused("the agent tools do not read".into()))
    }
}

fn work(fake: &Fake) -> Work<Fake> {
    Work::new(
        fake.clone(),
        Some(Duration::from_secs(90)),
        Some(Duration::from_secs(30)),
    )
}

#[tokio::test(start_paused = true)]
async fn a_held_item_is_extended_every_30_seconds() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(95)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 3);
}

#[tokio::test(start_paused = true)]
async fn completing_stops_the_extensions() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(35)).await;
    w.complete("a1", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_refused_complete_keeps_the_claim_alive() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().complete = Some("refused");
    assert!(w.complete("a1", json!({})).await.is_err());
    tokio::time::sleep(Duration::from_secs(65)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 2);
}

#[tokio::test(start_paused = true)]
async fn a_lost_claim_is_reported_by_the_next_call() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().extend = Some("lost");
    tokio::time::sleep(Duration::from_secs(35)).await;
    let err = w.next(None).await.unwrap_err();
    assert!(err.contains("lapsed"), "{err}");
    // Said once: the agent may ask for work again.
    assert!(w.next(None).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn the_extension_loop_sends_the_latest_usage_the_agent_reported() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(35)).await;
    let first = json!([{ "model": "m", "unit": "tokens", "input": 10 }]);
    w.report_usage("a1", first.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(30)).await;
    let latest = json!([{ "model": "m", "unit": "tokens", "input": 25 }]);
    w.report_usage("a1", latest.clone()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(30)).await;
    let sent: Vec<Value> = fake
        .bodies("/v1/work/extend")
        .into_iter()
        .map(|b| b["usage"].clone())
        .collect();
    // None until the agent reports any, then each extension carries the latest.
    assert_eq!(sent, [Value::Null, first, latest.clone()]);
    // An extension the agent asks for carries it too.
    w.extend("a1").await.unwrap();
    assert_eq!(
        fake.bodies("/v1/work/extend").last().unwrap()["usage"],
        latest
    );
}

#[tokio::test(start_paused = true)]
async fn usage_is_kept_only_for_the_held_item() {
    let fake = Fake::default();
    let w = work(&fake);
    let usage = json!([{ "model": "m", "unit": "aic", "milli": 5 }]);
    assert!(w.report_usage("a1", usage.clone()).await.is_err());
    w.next(None).await.unwrap();
    let err = w.report_usage("b2", usage.clone()).await.unwrap_err();
    assert!(err.contains("do not hold b2"), "{err}");
    w.report_usage("a1", usage).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_extension_refused_over_budget_ends_the_claim_and_says_why() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().extend = Some("over_budget");
    tokio::time::sleep(Duration::from_secs(35)).await;
    let err = w.next(None).await.unwrap_err();
    assert!(err.contains("cost budget is spent"), "{err}");
    // The loop stopped with the claim.
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
    assert!(w.held_item().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn an_extension_asked_for_over_budget_drops_the_claim() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().extend = Some("over_budget");
    let err = w.extend("a1").await.unwrap_err();
    assert!(err.contains("cost budget is spent"), "{err}");
    assert!(w.held_item().await.is_none());
    tokio::time::sleep(Duration::from_secs(65)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_second_claim_while_holding_is_refused() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    let err = w.next(None).await.unwrap_err();
    assert!(err.contains("already hold a1"), "{err}");
    assert_eq!(fake.calls("/v1/work/next"), 1);
}

#[tokio::test(start_paused = true)]
async fn extensions_that_keep_failing_warn_the_agent() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().extend = Some("down");
    tokio::time::sleep(Duration::from_secs(65)).await;
    let err = w.next(None).await.unwrap_err();
    assert!(err.contains("claim at risk"), "{err}");
}

#[tokio::test(start_paused = true)]
async fn tools_default_to_the_held_item_and_pass_the_tracker_reason_through() {
    let fake = Fake::default();
    let w = work(&fake);
    assert_eq!(w.held_item().await, None);
    w.next(None).await.unwrap();
    assert_eq!(w.held_item().await.as_deref(), Some("a1"));
    // A tool call is forwarded to its route with the body as given.
    let reply = w
        .tool("/v1/work/post", json!({ "item": "a1", "key": "k" }))
        .await
        .unwrap();
    assert_eq!(reply["item"], "a1");
    assert_eq!(fake.calls("/v1/work/post"), 1);
    // A tool refusal does not release the claim: it is still extended.
    fake.0.lock().unwrap().complete = Some("refused");
    let err = w.tool("/v1/work/decide", json!({})).await.unwrap_err();
    assert_eq!(err, "open_children");
    tokio::time::sleep(Duration::from_secs(35)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
    assert_eq!(w.held_item().await.as_deref(), Some("a1"));
}

#[tokio::test(start_paused = true)]
async fn a_prerequisite_ends_the_claim_and_a_refused_one_keeps_it() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().complete = Some("refused");
    assert!(w.finish_post("a1", json!({})).await.is_err());
    assert_eq!(w.held_item().await.as_deref(), Some("a1"));
    fake.0.lock().unwrap().complete = None;
    w.finish_post("a1", json!({})).await.unwrap();
    assert_eq!(w.held_item().await, None);
    // The extender stopped with the claim.
    let seen = fake.calls("/v1/work/extend");
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.calls("/v1/work/extend"), seen);
}

#[tokio::test(start_paused = true)]
async fn a_prerequisite_from_triage_keeps_the_claim_extended() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().complete = Some("held");
    w.finish_post("a1", json!({})).await.unwrap();
    assert_eq!(w.held_item().await.as_deref(), Some("a1"));
    let seen = fake.calls("/v1/work/extend");
    tokio::time::sleep(Duration::from_secs(65)).await;
    assert!(fake.calls("/v1/work/extend") > seen);
}

#[tokio::test(start_paused = true)]
async fn terminal_calls_send_the_claims_attempt_so_a_retry_can_be_replayed() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    fake.0.lock().unwrap().complete = Some("down");
    assert!(w.complete("a1", json!({})).await.is_err());
    fake.0.lock().unwrap().complete = None;
    w.complete("a1", json!({})).await.unwrap();
    let sent = fake.bodies("/v1/work/complete");
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter().all(|b| b["attempt"] == 1 && b["claim"] == 7),
        "{sent:?}"
    );
    for path in ["/v1/work/release", "/v1/work/post"] {
        w.next(None).await.unwrap();
        if path == "/v1/work/release" {
            w.release("a1", None, None, json!({})).await.unwrap();
        } else {
            w.finish_post("a1", json!({ "item": "a1" })).await.unwrap();
        }
        assert_eq!(fake.bodies(path)[0]["attempt"], 1, "{path}");
        assert_eq!(fake.bodies(path)[0]["claim"], 7, "{path}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_terminal_call_for_an_item_not_held_sends_no_attempt() {
    let fake = Fake::default();
    let w = work(&fake);
    w.complete("a1", json!({})).await.unwrap();
    let sent = &fake.bodies("/v1/work/complete")[0];
    assert!(sent.get("attempt").is_none() && sent.get("claim").is_none());
}

#[tokio::test(start_paused = true)]
async fn work_next_sends_its_filters_and_peek_claims_nothing() {
    let fake = Fake::default();
    let w = work(&fake);
    let peeked = w
        .peek(
            Some(5),
            Vec::new(),
            json!({ "kinds": ["triage"], "tiers": [0] }),
        )
        .await
        .unwrap();
    assert!(!peeked.is_empty());
    assert_eq!(
        fake.bodies("/v1/work/peek"),
        [json!({ "limit": 5, "kinds": ["triage"], "tiers": [0] })]
    );
    // A peek holds nothing, so work_next is still free to claim.
    assert_eq!(fake.calls("/v1/work/extend"), 0);
    w.next_filtered(
        None,
        Vec::new(),
        json!({ "repo": "o/r", "exclude_roots": ["x1"] }),
    )
    .await
    .unwrap();
    assert_eq!(
        sent(&fake),
        [json!({ "repo": "o/r", "exclude_roots": ["x1"] })]
    );
}

#[tokio::test(start_paused = true)]
async fn a_pinned_filter_wins_over_what_the_agent_asks() {
    let fake = Fake::default();
    let w = Work::new(fake.clone(), None, None).pinned(json!({ "repo": "o/pinned", "tiers": [1] }));
    w.peek(
        None,
        Vec::new(),
        json!({ "repo": "o/other", "kinds": ["fix"] }),
    )
    .await
    .unwrap();
    w.next_filtered(None, Vec::new(), json!({ "repo": "o/other" }))
        .await
        .unwrap();
    assert_eq!(
        fake.bodies("/v1/work/peek"),
        [json!({ "repo": "o/pinned", "kinds": ["fix"], "tiers": [1] })]
    );
    assert_eq!(sent(&fake), [json!({ "repo": "o/pinned", "tiers": [1] })]);
}

#[tokio::test(start_paused = true)]
async fn a_one_item_worker_takes_no_second_item_and_the_tracker_never_sees_the_flag() {
    let fake = Fake::default();
    let w = Work::new(fake.clone(), None, None).pinned(json!({ "one_item": true }));
    w.next(None).await.unwrap();
    let item = w.held_item().await.unwrap();
    w.complete(&item, json!({})).await.unwrap();
    let again = w.next(None).await.unwrap_err();
    assert!(again.contains("one item"), "{again}");
    assert_eq!(
        fake.calls("/v1/work/workers/finish"),
        1,
        "the tracker is told"
    );
    assert_eq!(sent(&fake), [json!({})]);
}

/// The `work_next` bodies without the procedures every one carries.
fn sent(fake: &Fake) -> Vec<Value> {
    fake.bodies("/v1/work/next")
        .into_iter()
        .map(|mut b| {
            assert!(b["procedures"]["fix"]["revision"].is_string(), "{b}");
            b.as_object_mut().unwrap().remove("procedures");
            b
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_worker_that_finishes_stops_extending_what_it_held() {
    let fake = Fake::default();
    let w = work(&fake);
    w.next(None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(35)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
    w.finish_worker().await.unwrap();
    assert_eq!(fake.calls("/v1/work/workers/finish"), 1);
    assert_eq!(w.held_item().await, None);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(fake.calls("/v1/work/extend"), 1);
}

#[tokio::test(start_paused = true)]
async fn each_claim_carries_its_kinds_procedure_and_the_first_the_skills() {
    let fake = Fake::default();
    let w = Work::new(fake.clone(), None, None);
    let first: Value = serde_json::from_str(&w.next(None).await.unwrap()).unwrap();
    assert_eq!(first["procedure"]["name"], "kbl-fix");
    assert!(
        first["procedure"]["text"]
            .as_str()
            .unwrap()
            .contains("Required result")
    );
    assert_eq!(first["skills"][0]["name"], "kbl-worker");
    assert_eq!(first["skills"][1]["name"], "kbl-escalate");
    let item = w.held_item().await.unwrap();
    w.complete(&item, json!({})).await.unwrap();
    let second: Value = serde_json::from_str(&w.next(None).await.unwrap()).unwrap();
    assert_eq!(
        second["procedure"]["name"], "kbl-fix",
        "every claim carries its procedure"
    );
    assert!(second.get("skills").is_none(), "the skills go out once");
    // The tracker is told the name and revision for each kind, never the text.
    let body = &fake.bodies("/v1/work/next")[0];
    assert_eq!(
        body["procedures"]["fix"]["revision"],
        first["procedure"]["revision"]
    );
    assert!(body["procedures"]["fix"].get("text").is_none());
}

#[tokio::test(start_paused = true)]
async fn a_worker_whose_procedures_did_not_load_claims_nothing() {
    let fake = Fake::default();
    let w = Work::new(fake.clone(), None, None).procedures(Err("fix.md is empty".into()));
    let e = w.next(None).await.unwrap_err();
    assert!(
        e.contains("did not load") && e.contains("fix.md is empty"),
        "{e}"
    );
    assert_eq!(
        fake.calls("/v1/work/next"),
        0,
        "no claim, so no try is spent"
    );
}

#[test]
fn a_verify_review_carries_the_verify_procedure_and_other_reviews_the_review_one() {
    let lib = Library::built_in();
    let sent = std::sync::atomic::AtomicBool::new(true);
    let mut verify = json!({ "claimed": true, "item": {
        "id": "v1", "work": "review",
        "review": { "pass": "verify", "tier": "r1", "pr": "o/r#1" },
        "verify": { "head": "abc", "scenarios": 1 },
    }});
    attach(&mut verify, &lib, &sent);
    assert_eq!(verify["procedure"]["name"], "kbl-verify");
    let mut review = json!({ "claimed": true, "item": {
        "id": "r1", "work": "review",
        "review": { "pass": "final", "tier": "r1", "pr": "o/r#1" },
    }});
    attach(&mut review, &lib, &sent);
    assert_eq!(review["procedure"]["name"], "kbl-review");
}
