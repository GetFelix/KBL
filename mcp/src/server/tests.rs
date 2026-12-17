use super::*;

#[test]
fn lists_the_run_info_tool_with_a_description() {
    let tools = Server::tool_router().list_all();
    let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "decide",
            "edit",
            "record_step",
            "run_info",
            "supervise_start",
            "supervise_status",
            "supervise_stop",
            "task_claim",
            "task_complete",
            "task_give_up",
            "task_post",
            "task_release",
            "work_answer",
            "work_ask",
            "work_complete",
            "work_context",
            "work_docs",
            "work_extend",
            "work_feature_finding",
            "work_finding",
            "work_link",
            "work_next",
            "work_peek",
            "work_post",
            "work_progress",
            "work_propose_link",
            "work_propose_ruling",
            "work_release",
            "work_retro_propose",
            "work_rules",
            "work_rulings",
            "work_scenario_result",
            "work_scenarios",
            "work_select",
            "work_triage",
            "work_verdict",
            "worker_finish"
        ]
    );
    assert!(tools.iter().all(|tool| tool.description.is_some()));
}

#[test]
fn a_decision_names_one_of_the_five_phases() {
    for p in PHASES {
        assert!(check_phase(p).is_ok());
    }
    let err = check_phase("guess").unwrap_err();
    assert!(
        err.contains("understand") && err.contains("verify"),
        "{err}"
    );
    assert!(check_phase("").is_err());
}

#[test]
fn a_decision_without_so_far_why_or_commit_is_refused() {
    assert!(check_decision("fix", "found it", "cheapest", "abc123").is_ok());
    assert_eq!(
        check_decision("fix", " ", "cheapest", "abc123").unwrap_err(),
        "refused: missing_field: so_far is needed"
    );
    assert_eq!(
        check_decision("fix", "found it", "", "abc123").unwrap_err(),
        "why is needed"
    );
    // The tracker's code, so a client matching on `missing_field` sees the
    // same refusal whether kbl-mcp or the tracker turned it away.
    let no_commit = check_decision("fix", "found it", "cheapest", "").unwrap_err();
    assert!(
        no_commit.starts_with("refused: missing_field"),
        "{no_commit}"
    );
    assert!(no_commit.contains("commit your work first"), "{no_commit}");
    assert!(check_decision("guess", "found it", "cheapest", "abc123").is_err());
}

#[test]
fn artifacts_in_a_reply_are_swapped_for_their_text() {
    let mut reply = json!({
        "context": [
            { "entry": "log", "text": { "artifact": "b-1" } },
            { "entry": "short", "text": { "text": "kept" } }
        ],
        "notes": [{ "text": { "artifact": "b-2" } }]
    });
    let mut ids = Vec::new();
    collect_artifacts(&reply, &mut ids);
    ids.sort();
    assert_eq!(ids, ["b-1", "b-2"]);
    let texts = [("b-1", "the long log"), ("b-2", "a long note")]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    swap_artifacts(&mut reply, &texts);
    assert_eq!(reply["context"][0]["text"]["text"], "the long log");
    assert_eq!(reply["context"][1]["text"]["text"], "kept");
    assert_eq!(reply["notes"][0]["text"]["text"], "a long note");
}

#[test]
fn a_finding_and_a_verdict_name_one_of_their_words() {
    assert!(check_one_of("verdict", "fix", &["fix", "defer", "dismiss"]).is_ok());
    let err = check_one_of("verdict", "ship", &["merge", "block"]).unwrap_err();
    assert!(err.contains("merge, block"));
}

#[test]
fn every_write_tool_takes_a_request_key_and_sends_it_on() {
    let writes = [
        "decide",
        "edit",
        "record_step",
        "work_answer",
        "work_ask",
        "work_context",
        "work_finding",
        "work_link",
        "work_post",
        "work_progress",
        "work_retro_propose",
        "work_scenario_result",
        "work_select",
        "work_triage",
        "work_verdict",
    ];
    let tools = Server::tool_router().list_all();
    for name in writes {
        let tool = tools.iter().find(|t| t.name == name).expect(name);
        let schema = serde_json::to_value(&tool.input_schema).unwrap();
        assert!(schema["properties"]["request_key"].is_object(), "{name}");
    }
    // The terminal calls replay by claim, so they take none.
    for name in ["work_complete", "work_release", "work_next", "work_extend"] {
        let tool = tools.iter().find(|t| t.name == name).expect(name);
        let schema = serde_json::to_value(&tool.input_schema).unwrap();
        assert!(schema["properties"]["request_key"].is_null(), "{name}");
    }
    let sent = with_key(json!({ "item": "a1" }), Some("k-1".into()));
    assert_eq!(sent, json!({ "item": "a1", "request_key": "k-1" }));
    assert_eq!(
        with_key(json!({ "item": "a1" }), None),
        json!({ "item": "a1" })
    );
}

#[test]
fn the_tool_span_names_a_listed_tool_and_hides_an_unlisted_one() {
    let capture = kbl_trace::capture();
    let router = Server::tool_router();
    for name in ["work_next", "secret-tool-9f3a"] {
        let span = tool_span(&router, name);
        span.in_scope(|| {});
        span.record("outcome", "ok");
    }
    let spans = capture.finished();
    assert_eq!(spans.len(), 2, "{spans:#?}");
    assert_eq!(spans[0].name, "mcp.tool work_next");
    assert_eq!(spans[0].attributes["tool"], "work_next");
    assert_eq!(spans[1].name, "mcp.tool unknown");
    assert_eq!(spans[1].attributes["tool"], "unknown");
    assert_eq!(spans[1].attributes["outcome"], "ok");
    assert!(!format!("{spans:?}").contains("secret-tool"));
}

/// A question asked in the host's chat never reaches Needs you, so every tool
/// an agent works through says where questions go.
#[test]
fn the_work_tools_send_questions_to_work_ask_not_the_host_chat() {
    let tools = Server::tool_router().list_all();
    for name in ["work_next", "work_ask", "work_release"] {
        let tool = tools.iter().find(|t| t.name == name).expect(name);
        let text = tool.description.as_deref().unwrap_or_default();
        assert!(
            text.contains("never") && text.contains("chat"),
            "{name}: {text}"
        );
    }
    let release = tools.iter().find(|t| t.name == "work_release").unwrap();
    let schema = serde_json::to_value(&release.input_schema).unwrap();
    assert!(schema["properties"]["why"].is_object());
}

/// Usage for the claim's extensions is checked the way the tracker reads it,
/// and work_progress and work_extend both take it.
#[test]
fn usage_so_far_is_checked_before_it_rides_the_extensions() {
    let arg = |model: &str, unit: &str| UsageArg {
        model: model.into(),
        unit: unit.into(),
        input: Some(10),
        output: None,
        cache_read: None,
        cache_write: None,
        milli: None,
    };
    let ok = usage_so_far(vec![arg("m", "tokens")]).unwrap();
    assert_eq!(ok, json!([{ "model": "m", "unit": "tokens", "input": 10 }]));
    let err = usage_so_far(vec![arg("m", "tokens"), arg("m", "tokens")]).unwrap_err();
    assert!(err.contains("twice"), "{err}");
    let err = usage_so_far(vec![arg("m", "dollars")]).unwrap_err();
    assert!(err.contains("tokens"), "{err}");
    let many = (0..17).map(|i| arg(&format!("m{i}"), "tokens")).collect();
    assert!(usage_so_far(many).unwrap_err().contains("at most 16"));
    let tools = Server::tool_router().list_all();
    for name in ["work_progress", "work_extend"] {
        let tool = tools.iter().find(|t| t.name == name).expect(name);
        let schema = serde_json::to_value(&tool.input_schema).unwrap();
        assert!(schema["properties"]["usage"].is_object(), "{name}");
    }
}
