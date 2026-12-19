use super::*;

/// A fresh empty directory of this test's own.
fn tempdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("kbl-proc-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn every_supported_kind_has_a_procedure_and_the_skills_name_both_tools() {
    let lib = Library::built_in();
    assert_eq!(
        kinds(),
        [
            "triage",
            "augment",
            "fix",
            "fix_check",
            "update_branch",
            "review",
            "fix_main",
            "spec_update",
            "rework",
            "analysis",
            "split",
            "question",
            "test",
            "resume",
            "retro",
            "architecture",
        ]
    );
    for k in kinds() {
        let p = lib.for_kind(k).expect(k);
        assert!(
            p.text.contains("Required result"),
            "{k} says what done means"
        );
        assert_eq!(p.revision.len(), 16);
    }
    assert!(
        lib.for_kind("feature").is_none(),
        "a feature is never handed out"
    );
    let verify = lib.for_pass("verify").expect("verify");
    assert_eq!(verify.name, "kbl-verify");
    assert!(verify.text.contains("Required result"));
    assert!(verify.text.contains("work_scenarios") && verify.text.contains("work_scenario_result"));
    assert!(lib.for_pass("final").is_none());
    assert!(!kinds().contains(&"verify"), "a pool takes no verify kind");
    assert!(Library::built_in().wire().get("verify").is_none());
    assert_eq!(lib.for_kind("fix_check"), lib.for_kind("update_branch"));
    // Each kind the tracker or the fold creates names the tools its result needs.
    for (kind, tool) in [
        ("review", "work_verdict"),
        ("review", "work_finding"),
        ("analysis", "work_propose_link"),
        ("question", "work_answer"),
        ("split", "work_post"),
        ("spec_update", "work_rulings"),
        ("rework", "rework_of"),
        ("fix_main", "main_log"),
        ("resume", "so_far"),
        ("retro", "work_context"),
        ("retro", "work_retro_propose"),
        ("retro", "work_complete"),
        ("architecture", "kbl-tool arch draft"),
        ("architecture", "kbl-tool arch calls"),
        ("architecture", "work_complete"),
        // The architecture slice in the context: where to start the map
        // update, what a reviewer holds the diff against, and a part missing.
        ("fix", "`architecture` slice"),
        ("review", "`architecture` slice"),
        ("triage", "why: outside"),
    ] {
        assert!(
            lib.for_kind(kind).unwrap().text.contains(tool),
            "{kind} names {tool}"
        );
    }
    let text = lib.instructions();
    assert!(text.contains("kbl-worker") && text.contains("kbl-escalate"));
    assert!(text.contains("work_progress") && text.contains("work_ask"));
    // The slice is the repo's text, and the worker is told so.
    assert!(text.contains("`architecture`") && text.contains("`source: repo`"));
}

#[test]
fn the_wire_names_each_kind_with_a_valid_reference() {
    let wire = Library::built_in().wire();
    let fix = &wire["fix"];
    assert_eq!(fix["name"], "kbl-fix");
    let r: kbl_core::work::ProcedureRef = serde_json::from_value(fix.clone()).unwrap();
    assert!(r.is_valid());
    assert!(
        wire.get("fix").and_then(|v| v.get("text")).is_none(),
        "the tracker gets the name and revision, not the text"
    );
}

#[test]
fn a_directory_replaces_a_procedure_by_file_and_its_revision_follows() {
    let dir = tempdir("own");
    std::fs::write(
        dir.join("fix.md"),
        "Our own fix procedure. Required result: a PR.",
    )
    .unwrap();
    let lib = Library::load(Some(dir.as_path())).unwrap();
    let built = Library::built_in();
    assert_ne!(
        lib.for_kind("fix").unwrap().revision,
        built.for_kind("fix").unwrap().revision
    );
    assert!(lib.for_kind("fix").unwrap().text.starts_with("Our own"));
    // A file the directory does not have stays built in.
    assert_eq!(lib.for_kind("triage"), built.for_kind("triage"));
}

#[test]
fn a_procedure_that_cannot_load_fails_the_whole_load() {
    let dir = tempdir("bad");
    std::fs::write(dir.join("triage.md"), "  \n").unwrap();
    assert!(format!("{:#}", Library::load(Some(dir.as_path())).unwrap_err()).contains("empty"));
    std::fs::write(dir.join("triage.md"), [0xff, 0xfe, 0x00]).unwrap();
    assert!(format!("{:#}", Library::load(Some(dir.as_path())).unwrap_err()).contains("UTF-8"));
    std::fs::write(dir.join("triage.md"), "x".repeat(MAX_TEXT as usize + 1)).unwrap();
    assert!(Library::load(Some(dir.as_path())).is_err());
    let missing = dir.join("nope");
    assert!(
        format!("{:#}", Library::load(Some(&missing)).unwrap_err()).contains("not a directory")
    );
}
