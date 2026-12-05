use super::*;

fn s(kind: DocKind, path: &str, text: &str) -> Result<DocSummary, ReadCode> {
    summarize(kind, path, text.as_bytes())
}

const API: &str = "
openapi: 3.0.3
paths:
  /orders/{id}:
    get:
      responses:
        '200':
          content:
            application/json:
              schema:
                $ref: '#/components/schemas/Order'
    put:
      requestBody:
        content:
          application/json:
            schema:
              $ref: ../models/order.json#/$defs/Order
      responses:
        '200':
          description: ok
components:
  schemas:
    Order:
      type: object
      properties:
        customer:
          $ref: ./customer.yaml
        site:
          $ref: https://example.com/site.json
";

#[test]
fn an_api_summary_lists_operations_and_the_files_their_bodies_name() {
    let got = s(DocKind::Api, "docs/api/orders.yaml", API).unwrap();
    assert_eq!(got.ops.len(), 2);
    assert_eq!(got.ops[0].key, "GET /orders/{id}");
    // The in-document ref is followed and the file behind it named; the URL is not.
    assert_eq!(got.ops[0].returns, ["docs/api/customer.yaml"]);
    assert!(got.ops[0].accepts.is_empty());
    assert_eq!(got.ops[1].key, "PUT /orders/{id}");
    assert_eq!(got.ops[1].accepts, ["docs/models/order.json#/$defs/Order"]);
    assert!(got.fits(DocKind::Api));
}

#[test]
fn an_in_document_ref_loop_ends() {
    let text = "openapi: 3.1.0\npaths:\n  /a:\n    get:\n      responses:\n        '200':\n          $ref: '#/x'\nx:\n  $ref: '#/y'\ny:\n  $ref: '#/x'\n";
    let got = s(DocKind::Api, "a.yaml", text).unwrap();
    assert!(got.ops[0].returns.is_empty());
}

#[test]
fn an_api_file_that_is_not_openapi_3_is_unsupported() {
    for text in ["openapi: 2.0\npaths: {}", "swagger: '2.0'", "paths: {}"] {
        assert_eq!(
            s(DocKind::Api, "a.yaml", text),
            Err(ReadCode::UnsupportedVersion)
        );
    }
}

#[test]
fn a_model_summary_lists_definitions_and_references_to_other_files() {
    let text = r##"{
      "$schema": "https://json-schema.org/draft/2020-12/schema",
      "$defs": {"Order": {"properties": {"c": {"$ref": "customer.json#/$defs/C"}}}, "Line": {}},
      "properties": {"o": {"$ref": "#/$defs/Order"}, "u": {"$ref": "https://x.test/a.json"},
                     "up": {"$ref": "../../../etc/passwd"}, "f": {"$ref": "line.json"}}
    }"##;
    let got = s(DocKind::Model, "schemas/order.json", text).unwrap();
    assert_eq!(got.defs, ["Line", "Order"]);
    let to: Vec<_> = got.refs.iter().map(|r| (&r.from[..], &r.to[..])).collect();
    assert_eq!(
        to,
        [
            (
                "/$defs/Order/properties/c",
                "schemas/customer.json#/$defs/C"
            ),
            ("/properties/f", "schemas/line.json"),
        ]
    );
    assert!(got.fits(DocKind::Model));
}

#[test]
fn a_schema_of_another_draft_is_unsupported() {
    let text = r#"{"$schema": "http://json-schema.org/draft-07/schema#"}"#;
    assert_eq!(
        s(DocKind::Model, "a.json", text),
        Err(ReadCode::UnsupportedVersion)
    );
}

#[test]
fn markdown_gives_slugs_outside_code_and_the_rulings_its_markers_name() {
    let text = "---\ntitle: x\n# not a heading\n---\n# Retention windows\n<!-- kbl: D3 D5 -->\n\n## Limits & edges\n```\n# in code\n<!-- kbl: D9 -->\n```\n## Limits & edges\n#### Closing #\nplain <!-- kbl: D1 --> text <!-- note -->\n    # indented code\n";
    let got = s(DocKind::Spec, "docs/spec.md", text).unwrap();
    assert_eq!(
        got.sections,
        [
            "retention-windows",
            "limits--edges",
            "limits--edges-1",
            "closing"
        ]
    );
    assert_eq!(got.covers, [1, 3, 5]);
    assert!(got.fits(DocKind::Spec));
}

#[test]
fn a_file_over_the_size_is_refused_before_it_is_parsed() {
    let big = vec![b'a'; MAX_DOC_BYTES + 1];
    assert_eq!(
        summarize(DocKind::Spec, "a.md", &big),
        Err(ReadCode::TooLarge)
    );
    assert_eq!(
        summarize(DocKind::Spec, "a.md", &big[..MAX_DOC_BYTES]).map(|s| s.sections.len()),
        Ok(0)
    );
}

#[test]
fn bytes_that_are_not_text_are_refused() {
    assert_eq!(
        summarize(DocKind::Spec, "a.md", &[0xff, 0xfe, 0x41]),
        Err(ReadCode::NotText)
    );
    assert_eq!(
        summarize(DocKind::Api, "a.yaml", b"openapi: 3.0.0\0"),
        Err(ReadCode::NotText)
    );
}

#[test]
fn nesting_past_the_depth_is_refused_in_yaml_and_json() {
    let depth = MAX_DOC_DEPTH + 1;
    let nested = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    assert_eq!(s(DocKind::Model, "a.json", &nested), Err(ReadCode::TooDeep));
    assert_eq!(s(DocKind::Api, "a.yaml", &nested), Err(ReadCode::TooDeep));
    // Far past the parser's own recursion limit: still a code, never a crash.
    let deep = "[".repeat(100_000);
    assert_eq!(s(DocKind::Model, "a.json", &deep), Err(ReadCode::TooDeep));
    assert!(matches!(
        s(DocKind::Api, "a.yaml", &deep),
        Err(ReadCode::TooDeep | ReadCode::BadSyntax)
    ));
}

#[test]
fn a_file_with_too_many_nodes_is_refused() {
    let items = vec!["1"; MAX_DOC_NODES + 1].join(",");
    let text = format!("[{items}]");
    assert!(text.len() <= MAX_DOC_BYTES);
    assert_eq!(s(DocKind::Model, "a.json", &text), Err(ReadCode::TooLarge));
    assert_eq!(s(DocKind::Api, "a.yaml", &text), Err(ReadCode::TooLarge));
}

#[test]
fn a_yaml_alias_is_never_expanded() {
    // The classic bomb: each level names the one before it ten times.
    let mut text = String::from("openapi: 3.0.0\nl0: &l0 [x, x, x, x, x, x, x, x, x, x]\n");
    for i in 1..9 {
        let prev = format!("*l{}", i - 1);
        let row = vec![prev; 10].join(", ");
        text.push_str(&format!("l{i}: &l{i} [{row}]\n"));
    }
    text.push_str("paths: {}\n");
    assert_eq!(s(DocKind::Api, "a.yaml", &text).map(|s| s.ops.len()), Ok(0));
}

#[test]
fn a_ref_that_leaves_the_repo_or_is_a_url_is_dropped() {
    let text = r#"{"properties": {
        "a": {"$ref": "../../x.json"}, "b": {"$ref": "/abs.json"}, "c": {"$ref": "file:///etc/passwd"},
        "d": {"$ref": "a\\b.json"}, "e": {"$ref": "ok.json"}, "f": {"$ref": "http://h/x.json"}}}"#;
    let got = s(DocKind::Model, "a/b.json", text).unwrap();
    assert_eq!(got.refs.len(), 1);
    assert_eq!(got.refs[0].to, "a/ok.json");
}

#[test]
fn syntax_that_does_not_parse_is_bad_syntax() {
    assert_eq!(s(DocKind::Model, "a.json", "{"), Err(ReadCode::BadSyntax));
    assert_eq!(
        s(DocKind::Api, "a.yaml", "a: [1,\nb: }"),
        Err(ReadCode::BadSyntax)
    );
}

#[test]
fn the_same_bytes_give_the_same_summary() {
    let a = s(DocKind::Api, "docs/api/orders.yaml", API).unwrap();
    let b = s(DocKind::Api, "docs/api/orders.yaml", API).unwrap();
    assert_eq!(a, b);
}

#[test]
fn a_summary_of_the_wrong_shape_or_over_a_cap_does_not_fit() {
    let ops = DocSummary {
        ops: vec![ApiOp {
            key: "GET /a".into(),
            accepts: vec![],
            returns: vec![],
        }],
        ..DocSummary::default()
    };
    assert!(ops.fits(DocKind::Api));
    assert!(!ops.fits(DocKind::Model));
    assert!(!ops.fits(DocKind::Spec));
    assert!(!ops.fits(DocKind::Flow));
    let many = DocSummary {
        sections: (0..=MAX_SECTIONS).map(|i| format!("s{i}")).collect(),
        ..DocSummary::default()
    };
    assert!(!many.fits(DocKind::Spec));
    let bad_ref = DocSummary {
        ops: vec![ApiOp {
            key: "GET /a".into(),
            accepts: vec!["../x.json".into()],
            returns: vec![],
        }],
        ..DocSummary::default()
    };
    assert!(!bad_ref.fits(DocKind::Api));
}
