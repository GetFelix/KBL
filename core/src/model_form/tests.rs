use serde_json::json;

use super::*;

const YAML: &str = "\
# The retention window model.
$schema: https://json-schema.org/draft/2020-12/schema
type: object
required: [id, days]
properties:
  id:
    type: string   # opaque
    description: The window's id
  days:
    type: integer
  kind:
    enum: [hot, cold]
  owner:
    $ref: owner.schema.json#/$defs/Owner
$defs:
  Tag:
    type: string
";

const JSON: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["id"],
  "properties": {
    "id": { "type": "string" },
    "tags": {
      "type": "array",
      "items": { "$ref": "#/$defs/Tag" }
    }
  },
  "$defs": {
    "Tag": { "type": "string" }
  }
}
"##;

fn change(path: &str, text: &str, e: Edit) -> String {
    let out = edit(path, text, &e).unwrap_or_else(|why| panic!("{e:?}: {why}"));
    apply(text, &out)
}

fn refused(path: &str, text: &str, e: Edit) -> String {
    edit(path, text, &e).expect_err("refused")
}

#[test]
fn the_form_reads_fields_required_enum_and_refs() {
    let f = form("models/window.schema.yaml", YAML).unwrap();
    assert_eq!(f.syntax, "yaml");
    assert_eq!(f.schemas.len(), 2);
    let root = &f.schemas[0];
    assert_eq!(root.kind.as_deref(), Some("object"));
    let names: Vec<&str> = root.fields.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["id", "days", "kind", "owner"]);
    assert!(root.fields[0].required && root.fields[1].required && !root.fields[2].required);
    assert_eq!(
        root.fields[0].description.as_deref(),
        Some("The window's id")
    );
    assert_eq!(root.fields[0].pointer, "/properties/id");
    assert_eq!(
        root.fields[2].choices.as_deref(),
        Some(&["hot".to_owned(), "cold".to_owned()][..])
    );
    assert_eq!(
        root.fields[3].reference.as_deref(),
        Some("owner.schema.json#/$defs/Owner")
    );
    assert_eq!(f.schemas[1].name, "Tag");
    assert_eq!(f.schemas[1].pointer, "/$defs/Tag");

    let j = form("m.json", JSON).unwrap();
    assert_eq!(j.syntax, "json");
    assert_eq!(
        j.schemas[0].fields[1].items_ref.as_deref(),
        Some("#/$defs/Tag")
    );
    assert_eq!(j.schemas[0].fields[1].items_type, None);
}

#[test]
fn a_scalar_change_touches_only_its_bytes() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::Set {
            pointer: "/properties/id/type".into(),
            value: json!("integer"),
        },
    );
    assert_eq!(
        out,
        YAML.replace("type: string   # opaque", "type: integer   # opaque")
    );
    let out = change(
        "m.yaml",
        YAML,
        Edit::Set {
            pointer: "/properties/id/description".into(),
            value: json!("Yes: a colon"),
        },
    );
    assert_eq!(
        out,
        YAML.replace(
            "description: The window's id",
            "description: \"Yes: a colon\""
        )
    );
    let out = change(
        "m.json",
        JSON,
        Edit::Set {
            pointer: "/properties/id/type".into(),
            value: json!("number"),
        },
    );
    assert_eq!(
        out,
        JSON.replacen(r#"{ "type": "string" }"#, r#"{ "type": "number" }"#, 1)
    );
}

#[test]
fn a_missing_key_is_added_beside_its_siblings() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::Set {
            pointer: "/properties/days/description".into(),
            value: json!("How long"),
        },
    );
    assert_eq!(
        out,
        YAML.replace(
            "  days:\n    type: integer\n",
            "  days:\n    type: integer\n    description: How long\n"
        )
    );
    let out = change(
        "m.json",
        JSON,
        Edit::Set {
            pointer: "/properties/id/format".into(),
            value: json!("uuid"),
        },
    );
    assert_eq!(
        out,
        JSON.replacen(
            r#"{ "type": "string" }"#,
            r#"{ "type": "string", "format": "uuid" }"#,
            1
        )
    );
    // A map that is missing too is made with the key.
    let out = change(
        "m.yaml",
        YAML,
        Edit::Set {
            pointer: "/properties/kind/items/type".into(),
            value: json!("string"),
        },
    );
    assert!(
        out.contains("  kind:\n    enum: [hot, cold]\n    items:\n      type: string\n"),
        "{out}"
    );
}

#[test]
fn adding_and_removing_fields_keeps_the_rest() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::AddField {
            schema: String::new(),
            name: "note".into(),
            kind: "string".into(),
        },
    );
    assert_eq!(
        out,
        YAML.replace(
            "    $ref: owner.schema.json#/$defs/Owner\n",
            "    $ref: owner.schema.json#/$defs/Owner\n  note:\n    type: string\n"
        )
    );
    assert_eq!(form("m.yaml", &out).unwrap().schemas[0].fields.len(), 5);

    // Removing a required field takes it out of required as well, in one change.
    let out = change(
        "m.yaml",
        YAML,
        Edit::RemoveField {
            schema: String::new(),
            name: "days".into(),
        },
    );
    assert_eq!(
        out,
        YAML.replace("required: [id, days]", "required: [id]")
            .replace("  days:\n    type: integer\n", "")
    );
    let out = change(
        "m.yaml",
        YAML,
        Edit::RemoveField {
            schema: String::new(),
            name: "owner".into(),
        },
    );
    assert_eq!(
        out,
        YAML.replace("  owner:\n    $ref: owner.schema.json#/$defs/Owner\n", "")
    );

    let out = change(
        "m.json",
        JSON,
        Edit::AddField {
            schema: String::new(),
            name: "n".into(),
            kind: "number".into(),
        },
    );
    assert!(out.contains("\"items\": { \"$ref\": \"#/$defs/Tag\" }\n    },\n    \"n\": {\n      \"type\": \"number\"\n    }\n  },"), "{out}");
    let out = change(
        "m.json",
        JSON,
        Edit::RemoveField {
            schema: String::new(),
            name: "id".into(),
        },
    );
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v.get("required").is_none());
    assert!(v["properties"].get("id").is_none() && v["properties"].get("tags").is_some());
    let out = change(
        "m.json",
        JSON,
        Edit::RemoveField {
            schema: String::new(),
            name: "tags".into(),
        },
    );
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["properties"], json!({ "id": { "type": "string" } }));
}

#[test]
fn renaming_a_field_renames_its_required_entry() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::RenameField {
            schema: String::new(),
            from: "days".into(),
            to: "retention days".into(),
        },
    );
    assert_eq!(
        out,
        YAML.replace("required: [id, days]", "required: [id, retention days]")
            .replace("  days:\n", "  retention days:\n")
    );
    assert_eq!(
        refused(
            "m.yaml",
            YAML,
            Edit::RenameField {
                schema: String::new(),
                from: "days".into(),
                to: "id".into()
            }
        ),
        "There is already a key named id."
    );
}

#[test]
fn required_is_added_and_removed_as_a_list() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::Required {
            schema: String::new(),
            name: "kind".into(),
            on: true,
        },
    );
    assert!(out.contains("required: [id, days, kind]\n"), "{out}");
    let out = change(
        "m.yaml",
        YAML,
        Edit::Required {
            schema: "/$defs/Tag".into(),
            name: "x".into(),
            on: true,
        },
    );
    assert!(
        out.contains("  Tag:\n    type: string\n    required:\n      - x\n"),
        "{out}"
    );
    let block = "type: object\nrequired:\n  - a\n  - b\nproperties:\n  a: {}\n  b: {}\n";
    assert_eq!(
        change(
            "m.yaml",
            block,
            Edit::Required {
                schema: String::new(),
                name: "a".into(),
                on: false
            }
        ),
        block.replace("  - a\n", "")
    );
    let one = "required:\n  - a\nproperties:\n  a: {}\n";
    assert_eq!(
        change(
            "m.yaml",
            one,
            Edit::Required {
                schema: String::new(),
                name: "a".into(),
                on: false
            }
        ),
        "properties:\n  a: {}\n"
    );
    assert_eq!(
        refused(
            "m.yaml",
            one,
            Edit::Required {
                schema: String::new(),
                name: "a".into(),
                on: true
            }
        ),
        "Nothing to change."
    );
}

#[test]
fn a_definition_goes_in_the_table_the_file_uses() {
    let out = change(
        "m.yaml",
        YAML,
        Edit::AddDef {
            name: "Owner".into(),
            kind: "object".into(),
        },
    );
    assert!(
        out.ends_with("  Tag:\n    type: string\n  Owner:\n    type: object\n"),
        "{out}"
    );
    let old = "definitions:\n  A:\n    type: string\n";
    assert_eq!(
        change(
            "m.yaml",
            old,
            Edit::AddDef {
                name: "B".into(),
                kind: "string".into()
            }
        ),
        format!("{old}  B:\n    type: string\n")
    );
    let bare = "type: object\n";
    assert_eq!(
        change(
            "m.yaml",
            bare,
            Edit::AddDef {
                name: "B".into(),
                kind: "string".into()
            }
        ),
        "type: object\n$defs:\n  B:\n    type: string\n"
    );
    assert!(
        refused(
            "m.yaml",
            bare,
            Edit::AddDef {
                name: "B".into(),
                kind: "text".into()
            }
        )
        .contains("not a JSON Schema type")
    );
}

#[test]
fn locked_parts_are_left_to_text_mode() {
    let anchored = "properties:\n  a: &base\n    type: string\n  b: *base\n  c:\n    description: |\n      Long\n      text\n";
    let f = form("m.yaml", anchored).unwrap();
    assert!(
        f.schemas[0]
            .fields
            .iter()
            .all(|x| x.lock.is_some() || x.name == "c")
    );
    assert!(
        refused(
            "m.yaml",
            anchored,
            Edit::Set {
                pointer: "/properties/a/type".into(),
                value: json!("number")
            }
        )
        .starts_with("This part is edited in Text mode only.")
    );
    assert!(
        refused(
            "m.yaml",
            anchored,
            Edit::Set {
                pointer: "/properties/c/description".into(),
                value: json!("x")
            }
        )
        .contains("block of text")
    );
    // A field after the block text can still be added, below its lines.
    let out = change(
        "m.yaml",
        anchored,
        Edit::Set {
            pointer: "/properties/c/type".into(),
            value: json!("string"),
        },
    );
    assert!(
        out.ends_with("      Long\n      text\n    type: string\n"),
        "{out}"
    );
    let merged = "base: &b\n  type: string\nx:\n  <<: *b\n  title: t\n";
    assert!(
        refused(
            "m.yaml",
            merged,
            Edit::Set {
                pointer: "/x/title".into(),
                value: json!("u")
            }
        )
        .contains("merge key")
    );
}

#[test]
fn bombs_and_bad_files_are_refused() {
    let deep = "[".repeat(100) + &"]".repeat(100);
    assert_eq!(form("m.json", &deep), Err(ReadCode::TooDeep));
    assert_eq!(form("m.json", "{\"a\": }"), Err(ReadCode::BadSyntax));
    let laughs = "a: &a [x, x]\nb: &b [*a, *a]\nc: [*b, *b, *b]\n";
    assert!(form("m.yaml", laughs).is_ok());
    assert!(
        edit(
            "m.yaml",
            "a: [",
            &Edit::Remove {
                pointer: "/a".into()
            }
        )
        .unwrap_err()
        .contains("does not parse")
    );
    assert_eq!(
        form("m.json", &"x".repeat(300_000)),
        Err(ReadCode::TooLarge)
    );
}

#[test]
fn the_check_names_what_is_wrong_and_where() {
    let bad = "type: thing\nrequired: [a, a, b]\nproperties:\n  a:\n    $ref: '#/$defs/Missing'\n  c:\n    $ref: other.json#/$defs/X\n  d:\n    $ref: https://example.com/s.json\n  e:\n    enum: []\n  f:\n    $ref: owner.json#/$defs/Nope\n";
    let linked = [Linked {
        path: "models/owner.json".into(),
        defs: vec!["Owner".into()],
    }];
    let ps = problems("models/m.yaml", bad, &linked);
    let msgs: Vec<&str> = ps.iter().map(|p| p.message.as_str()).collect();
    assert!(msgs.contains(&"thing is not a JSON Schema type. Use string, number, integer, boolean, object, array or null."));
    assert!(msgs.contains(&"required names a twice."));
    assert!(msgs.contains(&"required names b, which is not a property here."));
    assert!(msgs.contains(&"$ref #/$defs/Missing names nothing in this file."));
    assert!(msgs.contains(&"$ref other.json is not a linked artifact of this feature."));
    assert!(msgs.contains(
        &"$ref https://example.com/s.json points outside the repo. KBL never follows it."
    ));
    assert!(msgs.contains(&"enum lists no value, so nothing would be valid."));
    assert!(msgs.contains(&"owner.json defines no Nope, as it was last read."));
    assert_eq!(ps[0].pointer, "/type");
    assert_eq!(ps[0].at, 6);
    assert!(
        problems(
            "m.yaml",
            YAML,
            &[Linked {
                path: "owner.schema.json".into(),
                defs: vec![]
            }]
        )
        .is_empty()
    );
    assert_eq!(problems("m.json", "{", &[]).len(), 1);
}

#[test]
fn the_reference_graph_places_what_is_referred_to_first() {
    let g = ref_graph("m.json", JSON).unwrap();
    let labels: Vec<&str> = g.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["Root", "Tag"]);
    assert_eq!(g.edges, [(0, 1)]);
    assert!(g.nodes[1].col < g.nodes[0].col);
    let g = ref_graph("models/m.yaml", YAML).unwrap();
    assert_eq!(g.nodes[2].label, "owner.schema.json Owner");
    assert!(g.nodes[2].external);
}

#[test]
fn relative_paths_round_trip() {
    assert_eq!(relative("models/a.json", "models/b.json"), "b.json");
    assert_eq!(relative("models/a.json", "api/x/b.json"), "../api/x/b.json");
    assert_eq!(relative("a.json", "models/b.json"), "models/b.json");
    for (own, to) in [
        ("models/a.json", "api/x/b.json"),
        ("a/b/c.json", "a/d.json"),
        ("a.json", "b.json"),
    ] {
        assert_eq!(resolve(own, &relative(own, to)).as_deref(), Some(to));
    }
    assert_eq!(resolve("a.json", "../x.json"), None);
}

#[test]
fn every_edit_leaves_a_file_that_reads_the_same_elsewhere() {
    // A run of changes, each checked to parse and to keep the comment line.
    let mut t = YAML.to_owned();
    for e in [
        Edit::AddField {
            schema: String::new(),
            name: "a".into(),
            kind: "string".into(),
        },
        Edit::Required {
            schema: String::new(),
            name: "a".into(),
            on: true,
        },
        Edit::Set {
            pointer: "/properties/a/enum".into(),
            value: json!(["x", "y"]),
        },
        Edit::Push {
            pointer: "/properties/a/enum".into(),
            value: json!("z"),
        },
        Edit::Remove {
            pointer: "/properties/a/enum/0".into(),
        },
        Edit::RenameField {
            schema: String::new(),
            from: "a".into(),
            to: "b".into(),
        },
        Edit::RemoveField {
            schema: String::new(),
            name: "b".into(),
        },
    ] {
        t = change("m.yaml", &t, e);
        assert!(t.starts_with("# The retention window model.\n"));
        assert!(t.contains("type: string   # opaque"));
    }
    assert_eq!(t, YAML);
}

#[test]
fn wide_characters_and_block_text_before_a_change() {
    let text = "description: |\n  Ünïcode 🎉 text\n  more ✓\ntitle: Café\ntype: string\n";
    let e = edit(
        "m.yaml",
        text,
        &Edit::Set {
            pointer: "/type".into(),
            value: serde_json::json!("integer"),
        },
    )
    .unwrap();
    assert_eq!(&text[e.start..e.end], "string");
    let e = edit(
        "m.yaml",
        text,
        &Edit::Set {
            pointer: "/title".into(),
            value: serde_json::json!("Thé"),
        },
    )
    .unwrap();
    assert_eq!(&text[e.start..e.end], "Café");
}
