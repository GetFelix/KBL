//! The code routes of a feature (docs/design/spec-editor.md#call-graph): a
//! triager links code, a viewer searches it, and only the ingest token stores
//! a call graph, sent as the raw body and refused over 16 MiB. What is
//! stored and read back is in `tracker::tests::code`, on a broker with a cache.

use kbl_core::callgraph::{CallGraph, Node};

use super::docs::{app_at_31, docs_of};
use super::*;

const C1: &str = "1111111111111111111111111111111111111111";

async fn raw(app: &Router, path: &str, token: &str, body: Vec<u8>) -> (StatusCode, Value) {
    let req = Request::post(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn graph() -> Vec<u8> {
    let node = |s: &str| Node {
        symbol: s.into(),
        file: "src/lib.rs".into(),
        line: 1,
    };
    CallGraph::new(C1.into(), vec![node("orders::retain().")], vec![])
        .unwrap()
        .to_json()
}

#[tokio::test]
async fn a_triager_links_code_a_viewer_searches_and_only_ingest_stores_a_call_graph() {
    let (o, f, a, _) = app_at_31().await;
    let body = json!({"feature": f, "item": a, "repo": "o/r", "symbol": "orders::retain()."});
    for token in ["tok-viw", "tok-rae", "tok-w1"] {
        let (status, body) = call(
            &o.app,
            "/v1/work/features/code/link",
            Some(token),
            body.clone(),
        )
        .await;
        assert_ne!(status, StatusCode::OK, "{token}: {body}");
    }
    let (status, got) = call(
        &o.app,
        "/v1/work/features/code/link",
        Some("tok-tri"),
        body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(
        docs_of(&o.app, &f).await["code"]["links"][0]["item"],
        json!(a)
    );
    // An unknown field is refused, so a typo writes nothing.
    let mut typo = body.clone();
    typo["symbl"] = json!("x");
    let (status, _) = call(
        &o.app,
        "/v1/work/features/code/unlink",
        Some("tok-tri"),
        typo,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Only ingest stores a call graph, and over 16 MiB it never reaches the check.
    let path = format!("/v1/ingest/callgraphs?repo=o/r&commit={C1}");
    let (status, _) = raw(&o.app, &path, "tok-ops", graph()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let big = vec![b' '; kbl_core::callgraph::MAX_INDEX_BYTES + 1];
    let (status, _) = raw(&o.app, &path, "tok-i1", big).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    // The tracker checks the file again before it stores anything.
    let mut forged = graph();
    forged.truncate(forged.len() - 1);
    let (status, body) = raw(&o.app, &path, "tok-i1", forged).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("bad_syntax"));
    let other = format!("/v1/ingest/callgraphs?repo=someone/else&commit={C1}");
    let (status, body) = raw(&o.app, &other, "tok-i1", graph()).await;
    assert_eq!(why(&body), Some("not_wanted"), "{status}");
    // A person's token writes no read of a call graph, and ingest no code link.
    let read = json!({"record": {"kind": "code_index_read", "repo": "o/r", "commit": C1,
        "digest": "b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI", "symbols": 1, "edges": 0}});
    let (status, _) = call(&o.app, "/v1/ingest/records", Some("tok-ops"), read).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let linked =
        json!({"record": {"kind": "item_code_linked", "item": a, "repo": "o/r", "symbol": "x"}});
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), linked).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("not_allowed"));

    let search = json!({"feature": f, "repo": "o/r", "query": "orders::"});
    let (status, found) = call(
        &o.app,
        "/v1/work/features/code/symbols",
        Some("tok-viw"),
        search.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    // Nothing read yet: no index to search, which the form says.
    assert!(found["index"].is_null());
    let (status, _) = call(
        &o.app,
        "/v1/work/features/code/symbols",
        Some("tok-w1"),
        search.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A viewer's searches are counted; past the window's count they wait.
    let n = crate::tracker::code::SEARCHES_PER_WINDOW;
    let mut last = StatusCode::OK;
    for _ in 0..n {
        last = call(
            &o.app,
            "/v1/work/features/code/symbols",
            Some("tok-lee"),
            search.clone(),
        )
        .await
        .0;
    }
    assert_eq!(last, StatusCode::OK);
    let (status, body) = call(
        &o.app,
        "/v1/work/features/code/symbols",
        Some("tok-lee"),
        search,
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(why(&body), Some("rate_limited"));
    // No analysis yet, so no slice.
    let (status, got) = call(
        &o.app,
        "/v1/work/features/code/slice",
        Some("tok-viw"),
        json!({"feature": f, "repo": "o/r"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert!(got["slice"].is_null());
}
