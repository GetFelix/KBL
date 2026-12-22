//! Every cell of the grant table in docs/design.md, tried on a running Felix
//! with each identity's own token, past `kbl-mcp`. Needs the development
//! stack: `dev/up.sh`, then `cargo test -p kbl-tool -- --ignored`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use felix_client::{AckMode, Connection};
use kbl_core::names::{Resources, RunId, WORKERS_GROUP};

use crate::felix::{Session, Target};

const TENANT: &str = "agents";
const NAMESPACE: &str = "default";
const IDP: &str = "http://127.0.0.1:9400";
const IDENTITIES: [&str; 5] = ["planner", "w1", "w2", "runtime", "viewer"];
const BOARD_KEYS: [&str; 6] = ["plan-a", "w1-a", "w10-a", "w2-a", "shared-a", "other"];

fn target(id_token: Option<String>) -> Target {
    Target {
        tenant: TENANT.into(),
        namespace: NAMESPACE.into(),
        control_plane: "http://127.0.0.1:8443".into(),
        idp: IDP.into(),
        id_token,
        broker: "127.0.0.1:5000".into(),
        broker_ca: concat!(env!("CARGO_MANIFEST_DIR"), "/../dev/state/broker-cert.pem").into(),
        broker_name: "localhost".into(),
    }
}

async fn sign_in(subject: &str) -> Session {
    let url = format!("{IDP}/token?sub={subject}&aud=kbl");
    let body: serde_json::Value = reqwest::get(url).await.unwrap().json().await.unwrap();
    let token = body["id_token"].as_str().unwrap().to_owned();
    Session::sign_in(target(Some(token))).await.unwrap()
}

#[derive(Debug, Clone, Copy)]
enum Op<'a> {
    Publish(&'a str),
    Subscribe(&'a str),
    Take(&'a str),
    Put(&'a str, &'a str),
    Get(&'a str, &'a str),
    Add(&'a str, &'a str),
    Count(&'a str, &'a str),
}

async fn run_op(conn: &Connection, op: Op<'_>) -> anyhow::Result<()> {
    let (t, ns) = (TENANT, NAMESPACE);
    match op {
        Op::Publish(s) => {
            let publisher = conn.publisher().await?;
            publisher
                .publish(t, ns, s, b"probe".to_vec(), AckMode::PerMessage)
                .await?;
        }
        Op::Subscribe(s) => drop(conn.subscribe(t, ns, s).await?),
        Op::Take(s) => drop(conn.group_poll(t, ns, s, 0, WORKERS_GROUP, 1).await?),
        Op::Put(c, k) => {
            conn.cache_put(t, ns, c, k, b"probe".to_vec().into(), None)
                .await?
        }
        Op::Get(c, k) => drop(conn.cache_get(t, ns, c, k).await?),
        Op::Add(c, k) => drop(conn.counter_add(t, ns, c, k, 1).await?),
        Op::Count(c, k) => drop(conn.counter_get(t, ns, c, k).await?),
    }
    Ok(())
}

/// Whether Felix lets `session` do `op`. A new resource may not have a broker
/// yet, so anything but a success or a refusal is tried again for a while.
async fn allowed(session: &Session, op: Op<'_>) -> bool {
    let started = tokio::time::Instant::now();
    loop {
        let conn: Arc<Connection> = session.broker().await.unwrap().connection();
        match run_op(&conn, op).await {
            Ok(()) => return true,
            Err(e) if format!("{e:#}").to_lowercase().contains("forbidden") => return false,
            Err(e) => assert!(started.elapsed() < Duration::from_secs(60), "{op:?}: {e:#}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The table. Each row says who may do the operation; everyone else is refused.
fn table(names: &[String; 9]) -> Vec<(Op<'_>, Vec<&'static str>)> {
    let [
        log,
        tasks,
        msgs,
        board,
        leases,
        alive,
        results,
        blobs,
        spend,
    ] = names;
    let mut rows = Vec::new();
    let mut row = |op, who: &[&'static str]| rows.push((op, who.to_vec()));
    let agents = ["planner", "w1", "w2"];

    row(Op::Publish(log), &["planner", "w1", "w2", "runtime"]);
    row(Op::Subscribe(log), &["viewer"]);
    row(Op::Publish(tasks), &["planner"]);
    row(Op::Subscribe(tasks), &["viewer"]);
    row(Op::Take(tasks), &["w1", "w2"]);
    row(Op::Publish(msgs), &agents);
    row(Op::Subscribe(msgs), &["planner", "w1", "w2", "viewer"]);
    for key in BOARD_KEYS {
        let writer: &[&str] = match key {
            "plan-a" => &["planner"],
            "w1-a" => &["w1"],
            "w2-a" => &["w2"],
            "shared-a" => &["w1", "w2"],
            _ => &[],
        };
        row(Op::Put(board, key), writer);
        row(Op::Get(board, key), &["planner", "w1", "w2", "viewer"]);
    }
    row(Op::Put(leases, "k"), &agents);
    row(Op::Get(leases, "k"), &["viewer"]);
    row(Op::Put(alive, "k"), &["runtime"]);
    row(Op::Get(alive, "k"), &["planner", "viewer"]);
    row(Op::Put(results, "k"), &["w1", "w2"]);
    row(Op::Get(results, "k"), &["planner", "w1", "w2", "viewer"]);
    row(Op::Put(blobs, "k"), &["planner", "w1", "w2", "runtime"]);
    row(Op::Get(blobs, "k"), &IDENTITIES);
    row(Op::Add(spend, "k"), &["runtime"]);
    row(Op::Count(spend, "k"), &["planner", "w1", "w2", "viewer"]);
    rows
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the development stack (dev/up.sh)"]
async fn each_identity_can_do_exactly_what_the_table_says() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let id = format!("roles-{}", now.as_millis());
    crate::create(
        target(None),
        crate::CreateArgs {
            run: id.clone(),
            goal: "check the roles".into(),
            budget_micros: 1,
            workers: 2,
            issuer: None,
            viewers: vec!["someone".into()],
        },
    )
    .await
    .unwrap();

    let run = Resources::new(RunId::new(&id).unwrap());
    let names = run.all();
    let table = table(&names);

    let mut wrong = BTreeSet::new();
    let subjects = IDENTITIES
        .iter()
        .map(|name| (*name, format!("{NAMESPACE}/{id}/{name}")))
        .chain([("viewer", "someone".to_owned())]);
    for (name, subject) in subjects {
        let session = sign_in(&subject).await;
        for (op, who) in &table {
            let expected = who.contains(&name);
            if allowed(&session, *op).await != expected {
                wrong.insert(format!("{subject}: {op:?} should be allowed={expected}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // A worker takes, keeps, hands back, settles and gives up on a task; the
    // viewer, who may read the tasks, can do none of that.
    let tasks = run.tasks();
    let planner = sign_in(&format!("{NAMESPACE}/{id}/planner")).await;
    for _ in 0..4 {
        assert!(allowed(&planner, Op::Publish(&tasks)).await);
    }
    let worker = sign_in(&format!("{NAMESPACE}/{id}/w1")).await;
    let conn = worker.broker().await.unwrap().connection();
    let (t, ns) = (TENANT, NAMESPACE);
    let mut taken = Vec::new();
    for _ in 0..2 {
        let records = conn
            .group_poll(t, ns, &tasks, 0, WORKERS_GROUP, 1)
            .await
            .unwrap();
        taken.extend(records);
    }
    assert_eq!(taken.len(), 2);
    conn.group_extend(
        t,
        ns,
        &tasks,
        0,
        WORKERS_GROUP,
        &taken[0],
        Duration::from_secs(60),
    )
    .await
    .unwrap();
    conn.group_nack(t, ns, &tasks, 0, WORKERS_GROUP, &taken[0])
        .await
        .unwrap();
    conn.group_dead_letter(t, ns, &tasks, 0, WORKERS_GROUP, taken[1].offset)
        .await
        .unwrap();

    let viewer = sign_in(&format!("{NAMESPACE}/{id}/viewer")).await;
    let conn = viewer.broker().await.unwrap().connection();
    let refused = conn
        .group_ack(t, ns, &tasks, 0, WORKERS_GROUP, taken[1].offset)
        .await
        .unwrap_err();
    assert!(
        format!("{refused:#}").to_lowercase().contains("forbidden"),
        "{refused:#}"
    );
}
