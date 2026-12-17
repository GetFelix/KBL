//! A claim records the work procedure its client attached for the item's kind
//! (docs/design/kbl-builds-kbl.md, step 6).

use std::collections::BTreeMap;

use kbl_core::work::{ProcedureRef, WorkRecord};

use super::*;

fn fix_procedure() -> ProcedureRef {
    ProcedureRef {
        name: "kbl-fix".into(),
        revision: "0123456789abcdef".into(),
    }
}

fn with(procedures: &[(&str, ProcedureRef)]) -> Result<Filter, Error> {
    let map: BTreeMap<String, ProcedureRef> = procedures
        .iter()
        .map(|(k, p)| ((*k).to_owned(), p.clone()))
        .collect();
    Filter::default().with_procedures(&map)
}

async fn at(fake: &Fake, to: u32) -> Tracker<Fake> {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to })
        .await
        .unwrap();
    t
}

async fn ready(t: &Tracker<Fake>, id: &str) {
    for record in [
        WorkRecord::Imported {
            item: item(id),
            source: "github".into(),
            upstream_id: format!("GetFelix/KBL#{}", id.len()),
            title: format!("fix {id}"),
            labels: vec![],
            milestone: None,
            outside: false,
        },
        WorkRecord::Accepted {
            item: item(id),
            tier: Some(1),
            triage_skipped: None,
            admitted_by: None,
        },
    ] {
        t.person_record(key("gab"), record).await.unwrap();
    }
}

fn claim_of(fake: &Fake, id: &str) -> Option<ProcedureRef> {
    fake.log().into_iter().find_map(|l| match l.record {
        WorkRecord::Claimed {
            item: i, procedure, ..
        } if i == item(id) => Some(procedure),
        _ => None,
    })?
}

#[tokio::test]
async fn a_claim_records_the_procedure_for_its_kind_and_the_fold_keeps_it_on_the_attempt() {
    let fake = Fake::default();
    let t = at(&fake, 33).await;
    ready(&t, "a1").await;
    let f = with(&[
        ("fix", fix_procedure()),
        (
            "triage",
            ProcedureRef {
                name: "kbl-triage".into(),
                revision: "ab".into(),
            },
        ),
    ])
    .unwrap();
    let got = t
        .next_filtered(&agent("w1"), Duration::ZERO, &[], &f)
        .await
        .unwrap();
    assert_eq!(claimed_id(&got).as_deref(), Some("a1"));
    assert_eq!(
        claim_of(&fake, "a1"),
        Some(fix_procedure()),
        "the fix procedure, not the triage one"
    );
    let core = t.0.core.lock().await;
    assert_eq!(
        core.state.items[&item("a1")].paths[0].procedure,
        Some(fix_procedure())
    );
}

#[tokio::test]
async fn a_claim_on_an_older_log_records_none_and_is_not_refused() {
    let fake = Fake::default();
    let t = at(&fake, 32).await;
    ready(&t, "a1").await;
    let f = with(&[("fix", fix_procedure())]).unwrap();
    let got = t
        .next_filtered(&agent("w1"), Duration::ZERO, &[], &f)
        .await
        .unwrap();
    assert_eq!(claimed_id(&got).as_deref(), Some("a1"));
    assert_eq!(claim_of(&fake, "a1"), None);
}

#[tokio::test]
async fn a_kind_without_a_procedure_is_claimed_and_records_none() {
    let fake = Fake::default();
    let t = at(&fake, 33).await;
    ready(&t, "a1").await;
    let f = with(&[(
        "triage",
        ProcedureRef {
            name: "kbl-triage".into(),
            revision: "ab".into(),
        },
    )])
    .unwrap();
    t.next_filtered(&agent("w1"), Duration::ZERO, &[], &f)
        .await
        .unwrap();
    assert_eq!(claim_of(&fake, "a1"), None);
}

#[test]
fn a_procedure_out_of_shape_or_for_no_kind_is_refused() {
    for (kind, name, revision) in [
        ("fix", "Kbl Fix", "ab"),
        ("fix", "kbl-fix", "XYZ"),
        ("fix", "kbl-fix", ""),
        ("fix", &"a".repeat(65)[..], "ab"),
        ("mend", "kbl-fix", "ab"),
    ] {
        let p = ProcedureRef {
            name: name.into(),
            revision: revision.into(),
        };
        assert!(with(&[(kind, p)]).is_err(), "{kind} {name} {revision}");
    }
    assert!(with(&[("fix", fix_procedure())]).is_ok());
}
