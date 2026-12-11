use serde_json::json;

use super::*;

const PATH: &str = "api/orders.yaml";

const YAML: &str = "\
# Orders API.
openapi: 3.1.0
info:
  title: Orders
  version: '1'
servers:
  - url: https://api.example.com
    description: Production
security:
  - token: []
paths:
  /orders:
    get:
      summary: List orders   # newest first
      operationId: listOrders
      parameters:
        - name: limit
          in: query
          schema:
            type: integer
      responses:
        '200':
          description: The orders
          content:
            application/json:
              schema:
                $ref: ../models/order.json
    post:
      requestBody:
        content:
          application/json:
            schema:
              $ref: '#/components/schemas/NewOrder'
      responses:
        '201':
          description: Created
  /orders/{id}:
    parameters:
      - name: id
        in: path
        required: true
        schema:
          type: string
    get:
      responses:
        '200':
          description: One order
components:
  schemas:
    NewOrder:
      $ref: ../models/new-order.json
webhooks:
  orderShipped:
    post:
      responses:
        '200':
          description: OK
";

const JSON: &str = r##"{
  "openapi": "3.0.3",
  "info": { "title": "Orders", "version": "1" },
  "paths": {
    "/orders": {
      "get": {
        "summary": "List orders",
        "responses": {
          "200": { "description": "The orders" }
        }
      }
    }
  }
}
"##;

fn change(path: &str, text: &str, e: ApiEdit) -> String {
    let out = edit(path, text, &e).unwrap_or_else(|why| panic!("{e:?}: {why}"));
    apply(text, &out)
}

fn refused(path: &str, text: &str, e: ApiEdit) -> String {
    edit(path, text, &e).expect_err("refused")
}

#[test]
fn the_form_reads_paths_operations_parameters_bodies_and_responses() {
    let f = form(PATH, YAML).unwrap();
    assert_eq!(f.syntax, "yaml");
    assert_eq!(f.version.as_deref(), Some("3.1.0"));
    assert_eq!(f.title.as_deref(), Some("Orders"));
    let routes: Vec<&str> = f.paths.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(routes, ["/orders", "/orders/{id}"]);
    let list = &f.paths[0].ops[0];
    assert_eq!(list.key, "GET /orders");
    assert_eq!(list.pointer, "/paths/~1orders/get");
    assert_eq!(list.summary.as_deref(), Some("List orders"));
    assert_eq!(list.operation_id.as_deref(), Some("listOrders"));
    assert_eq!(list.params[0].name.as_deref(), Some("limit"));
    assert_eq!(list.params[0].location.as_deref(), Some("query"));
    assert!(!list.params[0].required);
    assert_eq!(
        list.params[0].schema.as_ref().unwrap().kind.as_deref(),
        Some("integer")
    );
    let ok = &list.responses[0];
    assert_eq!(ok.status, "200");
    assert_eq!(ok.pointer, "/paths/~1orders/get/responses/200");
    assert_eq!(ok.content[0].media, "application/json");
    assert_eq!(
        ok.content[0].schema.as_ref().unwrap().reference.as_deref(),
        Some("../models/order.json")
    );
    let create = &f.paths[0].ops[1];
    assert_eq!(create.method, "post");
    let body = create.body.as_ref().unwrap();
    assert_eq!(
        body.content[0]
            .schema
            .as_ref()
            .unwrap()
            .reference
            .as_deref(),
        Some("#/components/schemas/NewOrder")
    );
    let one = &f.paths[1];
    assert_eq!(one.params[0].name.as_deref(), Some("id"));
    assert!(one.params[0].required);
    // Servers, security and webhooks are shown; everything else is kept.
    let shown: Vec<(&str, &[String])> = f
        .shown
        .iter()
        .map(|s| (s.key.as_str(), s.lines.as_slice()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "servers",
                &["https://api.example.com: Production".to_owned()][..]
            ),
            ("security", &["token".to_owned()][..]),
            ("webhooks", &["orderShipped: POST".to_owned()][..]),
        ]
    );
    assert_eq!(f.kept, ["components"]);
    assert_eq!(f.schemas, ["NewOrder"]);

    let j = form("api/o.json", JSON).unwrap();
    assert_eq!(j.syntax, "json");
    assert_eq!(
        j.paths[0].ops[0].responses[0].description.as_deref(),
        Some("The orders")
    );
}

#[test]
fn a_text_change_touches_only_its_bytes() {
    let out = change(
        PATH,
        YAML,
        ApiEdit::Set {
            pointer: "/paths/~1orders/get/summary".into(),
            value: json!("All orders"),
        },
    );
    assert_eq!(
        out,
        YAML.replace("summary: List orders   #", "summary: All orders   #")
    );
    let out = change(
        "api/o.json",
        JSON,
        ApiEdit::Set {
            pointer: "/paths/~1orders/get/responses/200/description".into(),
            value: json!("Every order"),
        },
    );
    assert_eq!(out, JSON.replace("\"The orders\"", "\"Every order\""));
    // A missing key goes in beside its siblings.
    let out = change(
        PATH,
        YAML,
        ApiEdit::Set {
            pointer: "/paths/~1orders/post/summary".into(),
            value: json!("Place an order"),
        },
    );
    assert!(
        out.contains(
            "        '201':\n          description: Created\n      summary: Place an order\n"
        ),
        "{out}"
    );
}

#[test]
fn operations_and_paths_are_added_renamed_and_removed() {
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddOperation {
            path: "/orders/{id}".into(),
            method: "delete".into(),
        },
    );
    assert!(
        out.contains("          description: One order\n    delete:\n      responses:\n        \"200\":\n          description: OK\ncomponents:"),
        "{out}"
    );
    // A new path comes with its first operation.
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddOperation {
            path: "/refunds".into(),
            method: "post".into(),
        },
    );
    assert!(
        out.contains("  /refunds:\n    post:\n      responses:\n        \"200\":\n          description: OK\ncomponents:"),
        "{out}"
    );
    assert_eq!(form(PATH, &out).unwrap().paths.len(), 3);
    assert_eq!(
        refused(
            PATH,
            YAML,
            ApiEdit::AddOperation {
                path: "/orders".into(),
                method: "get".into()
            }
        ),
        "There is already a GET /orders."
    );
    assert!(
        refused(
            PATH,
            YAML,
            ApiEdit::AddOperation {
                path: "orders".into(),
                method: "get".into()
            }
        )
        .starts_with("A path starts with /")
    );
    // Removing the last operation of a path removes the path.
    let one = "openapi: 3.1.0\npaths:\n  /a:\n    get:\n      responses:\n        '200':\n          description: OK\n  /b:\n    get:\n      responses:\n        '200':\n          description: OK\n";
    assert_eq!(
        change(
            PATH,
            one,
            ApiEdit::RemoveOperation {
                path: "/a".into(),
                method: "get".into()
            }
        ),
        "openapi: 3.1.0\npaths:\n  /b:\n    get:\n      responses:\n        '200':\n          description: OK\n"
    );
    let out = change(
        PATH,
        YAML,
        ApiEdit::RemoveOperation {
            path: "/orders".into(),
            method: "post".into(),
        },
    );
    assert!(!out.contains("post:\n      requestBody") && out.contains("  /orders:\n    get:"));
    let out = change(
        PATH,
        YAML,
        ApiEdit::RenamePath {
            from: "/orders/{id}".into(),
            to: "/orders/{order}".into(),
        },
    );
    assert_eq!(
        out,
        YAML.replace("  /orders/{id}:\n", "  \"/orders/{order}\":\n")
    );
}

#[test]
fn parameters_responses_and_bodies_are_added_whole() {
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddParameter {
            at: "/paths/~1orders/get".into(),
            name: "after".into(),
            location: "query".into(),
        },
    );
    assert!(
        out.contains("            type: integer\n        - in: query\n          name: after\n          schema:\n            type: string\n      responses:"),
        "{out}"
    );
    // A path parameter is required, and a list that is missing is made.
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddParameter {
            at: "/paths/~1orders~1{id}/get".into(),
            name: "version".into(),
            location: "header".into(),
        },
    );
    assert!(
        out.contains("          description: One order\n      parameters:\n        - in: header\n          name: version\n"),
        "{out}"
    );
    let out = change(
        "api/o.json",
        JSON,
        ApiEdit::AddParameter {
            at: "/paths/~1orders/get".into(),
            name: "id".into(),
            location: "path".into(),
        },
    );
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v["paths"]["/orders"]["get"]["parameters"][0],
        json!({ "in": "path", "name": "id", "required": true, "schema": { "type": "string" } })
    );
    assert_eq!(
        refused(
            PATH,
            YAML,
            ApiEdit::AddParameter {
                at: "/paths/~1orders/get".into(),
                name: "limit".into(),
                location: "query".into()
            }
        ),
        "There is already a parameter limit in the query."
    );

    let out = change(
        PATH,
        YAML,
        ApiEdit::AddResponse {
            at: "/paths/~1orders/get".into(),
            status: "404".into(),
        },
    );
    assert!(
        out.contains("                $ref: ../models/order.json\n        \"404\":\n          description: Not found\n    post:"),
        "{out}"
    );
    assert!(
        refused(
            PATH,
            YAML,
            ApiEdit::AddResponse {
                at: "/paths/~1orders/get".into(),
                status: "abc".into()
            }
        )
        .starts_with("A status is")
    );
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddBody {
            at: "/paths/~1orders~1{id}/get".into(),
            media: "application/json".into(),
        },
    );
    assert!(
        out.contains("          description: One order\n      requestBody:\n        content:\n          application/json:\n            schema:\n              type: object\n"),
        "{out}"
    );
    let out = change(
        PATH,
        YAML,
        ApiEdit::AddContent {
            at: "/paths/~1orders/post/responses/201".into(),
            media: "application/json".into(),
        },
    );
    assert!(
        out.contains("          description: Created\n          content:\n            application/json:\n              schema:\n                type: object\n"),
        "{out}"
    );
    assert_eq!(
        refused(
            PATH,
            YAML,
            ApiEdit::AddBody {
                at: "/paths/~1orders/post".into(),
                media: "application/json".into()
            }
        ),
        "The operation already has a request body."
    );
}

#[test]
fn a_schema_becomes_a_ref_or_a_type_and_an_inline_object_is_left_alone() {
    let at = "/paths/~1orders~1{id}/get/responses/200/content/application~1json/schema";
    let with = YAML.replace(
        "          description: One order\n",
        "          description: One order\n          content:\n            application/json:\n              schema:\n                type: object\n                description: The order\n",
    );
    let out = change(
        PATH,
        &with,
        ApiEdit::Schema {
            pointer: at.into(),
            reference: Some("../models/order.json".into()),
            kind: None,
        },
    );
    assert!(
        out.contains("              schema:\n                $ref: ../models/order.json\n                description: The order\n"),
        "{out}"
    );
    let back = change(
        PATH,
        &out,
        ApiEdit::Schema {
            pointer: at.into(),
            reference: None,
            kind: Some("string".into()),
        },
    );
    assert!(back.contains("              schema:\n                description: The order\n                type: string\n"), "{back}");
    assert!(
        refused(
            PATH,
            &with,
            ApiEdit::Schema {
                pointer: at.into(),
                reference: Some("https://example.com/order.json".into()),
                kind: None
            }
        )
        .contains("never follows a URL")
    );
    let inline = with.replace(
        "                description: The order\n",
        "                properties:\n                  id:\n                    type: string\n",
    );
    let f = form(PATH, &inline).unwrap();
    let s = f.paths[1].ops[0].responses[0].content[0]
        .schema
        .as_ref()
        .unwrap();
    assert_eq!(s.fields, ["id"]);
    assert!(s.replace_lock.is_some());
    assert!(
        refused(
            PATH,
            &inline,
            ApiEdit::Schema {
                pointer: at.into(),
                reference: Some("../models/order.json".into()),
                kind: None
            }
        )
        .starts_with("This schema is changed in Text mode.")
    );
}

#[test]
fn locked_parts_are_left_to_text_mode() {
    let anchored = "openapi: 3.1.0\npaths:\n  /a:\n    get: &op\n      responses:\n        '200':\n          description: OK\n  /b:\n    get: *op\n";
    let f = form(PATH, anchored).unwrap();
    assert!(f.paths[0].ops[0].lock.is_some());
    assert!(f.paths[1].ops[0].lock.is_some());
    assert!(
        refused(
            PATH,
            anchored,
            ApiEdit::Set {
                pointer: "/paths/~1a/get/summary".into(),
                value: json!("x")
            }
        )
        .starts_with("This part is edited in Text mode only.")
    );
    let block = "openapi: 3.1.0\npaths:\n  /a:\n    get:\n      description: |\n        Long\n        text\n      responses: {}\n";
    let f = form(PATH, block).unwrap();
    assert!(
        f.paths[0].ops[0].locked["description"].contains("block of text"),
        "{:?}",
        f.paths[0].ops[0].locked
    );
    let referred = "openapi: 3.1.0\npaths:\n  /a:\n    $ref: other.yaml#/paths/~1a\n";
    assert_eq!(
        form(PATH, referred).unwrap().paths[0].lock,
        Some(LOCK_PATH_REF)
    );
}

#[test]
fn bombs_and_bad_files_are_refused() {
    let deep = "[".repeat(100) + &"]".repeat(100);
    assert_eq!(form("a.json", &deep), Err(ReadCode::TooDeep));
    assert_eq!(form("a.json", "{\"a\": }"), Err(ReadCode::BadSyntax));
    let laughs = "openapi: 3.1.0\na: &a [x, x]\nb: &b [*a, *a]\nc: [*b, *b, *b]\n";
    assert!(form(PATH, laughs).is_ok());
    assert_eq!(form(PATH, &"x".repeat(300_000)), Err(ReadCode::TooLarge));
    assert_eq!(problems("a.json", "{", &[]).len(), 1);
    assert_eq!(
        preview(PATH, "openapi: 2.0\n", 1, "acme/shop", &[]),
        Err(ReadCode::UnsupportedVersion)
    );
}

#[test]
fn the_check_names_what_is_wrong_and_where() {
    let bad = "\
openapi: 3.0.3
paths:
  orders:
    get:
      operationId: a
  /orders/{id}:
    get:
      operationId: a
      parameters:
        - name: id
          in: path
          schema:
            type: thing
        - name: q
          in: body
          schema:
            type: string
        - name: q
          in: body
          schema:
            type: string
      requestBody:
        content: {}
      responses:
        '600':
          description: Odd
        '200':
          content:
            json:
              schema:
                $ref: ../models/missing.json
  /items/{item}:
    get:
      responses:
        default:
          description: Fine
";
    let ps = problems(PATH, bad, &[]);
    let msgs: Vec<&str> = ps.iter().map(|p| p.message.as_str()).collect();
    for want in [
        "orders does not start with /. Each path in paths starts with /.",
        "An operation lists at least one response.",
        "operationId a is used by another operation too.",
        "A path parameter has required: true.",
        "thing is not a JSON Schema type. Use string, number, integer, boolean, object, array or null.",
        "body is not a place for a parameter. Use query, header, path or cookie.",
        "The parameter q in the body is listed twice.",
        "content lists no media type.",
        "600 is not a status. Use a code such as 200, a range such as 2XX, or default.",
        "A response has a description.",
        "json is not a media type such as application/json.",
        "$ref ../models/missing.json is not a linked artifact of this feature.",
        "GET /items/{item} has {item} in its path, but no path parameter named item.",
    ] {
        assert!(msgs.contains(&want), "missing {want:?} in {msgs:#?}");
    }
    let unlinked = ps
        .iter()
        .find(|p| p.message.contains("missing.json"))
        .unwrap();
    assert_eq!(unlinked.link.as_deref(), Some("models/missing.json"));
    assert_eq!(
        unlinked.pointer,
        "/paths/~1orders~1{id}/get/responses/200/content/json/schema/$ref"
    );
    assert_eq!(ps[0].pointer, "/paths/orders");
    // The sample file passes once its model files are linked.
    let linked = [
        Linked {
            path: "models/order.json".into(),
            defs: vec![],
        },
        Linked {
            path: "models/new-order.json".into(),
            defs: vec![],
        },
    ];
    assert_eq!(problems(PATH, YAML, &linked), []);
    assert!(
        problems(PATH, "info: {}\n", &[])[0]
            .message
            .contains("no OpenAPI version")
    );
    // A path parameter declared on the path item counts for every operation, and one not in the path is named.
    let extra = "openapi: 3.1.0\npaths:\n  /a:\n    parameters:\n      - name: b\n        in: path\n        required: true\n        schema:\n          type: string\n    get:\n      responses:\n        '200':\n          description: OK\n";
    assert_eq!(
        problems(PATH, extra, &[])[0].message,
        "The path parameter b is not in the path /a."
    );
}

#[test]
fn the_preview_lists_endpoints_and_the_rels_the_fold_would_derive() {
    let docs = [
        LinkedDoc {
            a: 2,
            repo: "acme/shop".into(),
            path: "models/order.json".into(),
        },
        LinkedDoc {
            a: 3,
            repo: "other/repo".into(),
            path: "models/new-order.json".into(),
        },
    ];
    let p = preview(PATH, YAML, 1, "acme/shop", &docs).unwrap();
    let keys: Vec<&str> = p.ops.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["GET /orders", "GET /orders/{id}", "POST /orders"]);
    assert_eq!(p.ops[0].summary.as_deref(), Some("List orders"));
    assert_eq!(
        p.ops[0].returns,
        [Named {
            reference: "models/order.json".into(),
            path: "models/order.json".into(),
            doc: Some(2)
        }]
    );
    // A file in another repo is not this repo's file, as in the fold.
    assert_eq!(p.ops[2].accepts[0].doc, None);
    assert_eq!(
        p.rels,
        [DerivedRel {
            from: 1,
            to: 2,
            rel: crate::work::RelKind::Returns
        }]
    );
    assert_eq!(p.unlinked, ["models/new-order.json"]);
}

#[test]
fn every_edit_leaves_a_file_that_reads_the_same_elsewhere() {
    let mut t = YAML.to_owned();
    for e in [
        ApiEdit::AddOperation {
            path: "/refunds".into(),
            method: "post".into(),
        },
        ApiEdit::AddParameter {
            at: "/paths/~1refunds/post".into(),
            name: "order".into(),
            location: "query".into(),
        },
        ApiEdit::AddBody {
            at: "/paths/~1refunds/post".into(),
            media: "application/json".into(),
        },
        ApiEdit::Schema {
            pointer: "/paths/~1refunds/post/requestBody/content/application~1json/schema".into(),
            reference: Some("../models/refund.json".into()),
            kind: None,
        },
        ApiEdit::AddResponse {
            at: "/paths/~1refunds/post".into(),
            status: "default".into(),
        },
        ApiEdit::Set {
            pointer: "/paths/~1refunds/post/summary".into(),
            value: json!("Refund an order"),
        },
        ApiEdit::RenamePath {
            from: "/refunds".into(),
            to: "/refund".into(),
        },
        ApiEdit::RemoveOperation {
            path: "/refund".into(),
            method: "post".into(),
        },
    ] {
        t = change(PATH, &t, e);
        assert!(t.starts_with("# Orders API.\n"));
        assert!(t.contains("summary: List orders   # newest first"));
        assert!(form(PATH, &t).is_ok(), "{t}");
    }
    assert_eq!(t, YAML);
}

#[test]
fn statuses() {
    for ok in ["200", "2XX", "default", "599", "100"] {
        assert!(status_ok(ok), "{ok}");
    }
    for bad in ["600", "20", "2xx", "099", "", "abc", "200 "] {
        assert!(!status_ok(bad), "{bad}");
    }
}
