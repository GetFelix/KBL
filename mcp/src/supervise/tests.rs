//! The pool against a scripted tracker and a shell script standing in for a
//! vendor's agent, so launch, stop, top-up and its brakes run for real.

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

#[derive(Clone, Default)]
struct Fake(Arc<StdMutex<Script>>);

#[derive(Default)]
struct Script {
    ready: Vec<Value>,
    cap: Option<usize>,
    started: Vec<Value>,
    stopped: Vec<String>,
    holds: BTreeMap<String, Value>,
    /// Workers an earlier process left live.
    left: Vec<String>,
    /// The profile the tracker lists for them.
    left_profile: Option<&'static str>,
    /// Starts land but their answer is lost.
    lose_start_reply: bool,
    /// Workers that reported they are done.
    finished: Vec<String>,
    /// The worker lists of each heartbeat.
    alive: Vec<Value>,
    /// Stops are refused with this text.
    refuse_stop: Option<&'static str>,
    /// Starts are refused with this text.
    refuse_start: Option<&'static str>,
    /// The dashboard request the tracker hands out, until it is answered.
    request: Option<Value>,
    /// Every poll's body, and every answer sent.
    polls: Vec<Value>,
    acks: Vec<Value>,
    /// Answers are lost on the way, so the request stays open.
    lose_ack: bool,
    /// The poll route is missing, as on a tracker older than it.
    refuse_poll: bool,
}

impl TrackerApi for Fake {
    async fn call(&self, path: &str, body: Value) -> Result<Value, CallError> {
        let mut s = self.0.lock().unwrap();
        match path {
            "/v1/work/peek" => Ok(json!({ "next": s.ready })),
            "/v1/work/workers" => {
                if let Some(why) = s.refuse_start {
                    return Err(CallError::Refused(why.into()));
                }
                let live = s.started.len().saturating_sub(s.stopped.len());
                if s.cap.is_some_and(|c| live >= c) {
                    return Err(CallError::Refused("refused: worker_cap".into()));
                }
                let name = body["worker"].as_str().unwrap().to_owned();
                s.started.push(body.clone());
                if s.lose_start_reply {
                    return Err(CallError::Down("the answer was lost".into()));
                }
                if body["exchange"] == json!(true) {
                    Ok(json!({ "worker": name, "code": format!("kblc_{name}") }))
                } else {
                    Ok(json!({ "worker": name, "token": format!("kblw_{name}") }))
                }
            }
            "/v1/work/pools/poll" => {
                s.polls.push(body);
                if s.refuse_poll {
                    return Err(CallError::Down("404 Not Found".into()));
                }
                Ok(json!({ "request": s.request }))
            }
            "/v1/work/pools/ack" => {
                s.acks.push(body);
                if s.lose_ack {
                    return Err(CallError::Down("the answer was lost".into()));
                }
                s.request = None;
                Ok(json!({ "kind": "pool_acknowledged" }))
            }
            "/v1/work/workers/alive" => {
                s.alive.push(body["workers"].clone());
                Ok(json!({ "written": true }))
            }
            "/v1/work/workers/stop" => {
                if let Some(why) = s.refuse_stop {
                    return Err(CallError::Refused(why.into()));
                }
                s.stopped.push(body["worker"].as_str().unwrap().to_owned());
                Ok(json!({ "kind": "worker_stopped" }))
            }
            _ => Err(CallError::Down(format!("no route {path}"))),
        }
    }

    async fn get(&self, path: &str) -> Result<Value, CallError> {
        assert_eq!(path, "/v1/work/workers");
        let s = self.0.lock().unwrap();
        let mut list: Vec<Value> = s
            .started
            .iter()
            .map(|b| {
                let name = b["worker"].as_str().unwrap();
                let done = s.finished.iter().any(|x| x == name);
                let stopped = done || s.stopped.iter().any(|x| x == name);
                json!({
                    "worker": name,
                    "finished": done,
                    "stopped_ms": if stopped { json!(1) } else { Value::Null },
                    "holds": s.holds.get(name).cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        for l in &s.left {
            if !s.stopped.contains(l) {
                list.push(json!({ "worker": l, "stopped_ms": null, "holds": null, "profile": s.left_profile }));
            }
        }
        Ok(json!({ "workers": list }))
    }
}

static DIRS: AtomicU32 = AtomicU32::new(0);

fn scratch() -> PathBuf {
    let n = DIRS.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("kbl-sup-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The stand-in agent: records its argv, environment and config file, then
/// exits with `EXIT` after `SLEEP` seconds.
const AGENT: &str = r#"
printf '%s\n' "$@" > "$PWD/argv"
env > "$PWD/env"
cp "$1" "$PWD/config.copy"
ls -l "$1" | cut -c1-10 > "$PWD/mode"
echo starting
[ "${EXIT:-0}" = 0 ] || echo "Not logged in" >&2
sleep "${SLEEP:-0}"
exit "${EXIT:-0}"
"#;

fn setup(dir: &Path, extra: &str, exit: &str, sleep: &str, fake: &Fake) -> Supervisor<Fake> {
    setup_with(dir, "", extra, exit, sleep, fake)
}

/// Like `setup`, with `top` among the config's top-level keys.
fn setup_with(
    dir: &Path,
    top: &str,
    extra: &str,
    exit: &str,
    sleep: &str,
    fake: &Fake,
) -> Supervisor<Fake> {
    let agent = dir.join("agent.sh");
    std::fs::write(&agent, AGENT).unwrap();
    let text = format!(
        r#"
state_dir = "{state}"
kbl_mcp = "/opt/kbl/kbl-mcp"
default_profile = "fake"
top_up_seconds = 5
{top}
[profiles.fake]
kind = "command"
vendor = "fake"
model = "small"
command = ["/bin/sh", "{agent}", "{{mcp_config_path}}", "--model", "{{model}}", "a b; rm -rf /", "{{worker}}"]
workdir = "{dir}/work/{{worker}}"
pass_env = ["PATH", "VENDOR_KEY"]
set_env = {{ EXIT = "{exit}", SLEEP = "{sleep}" }}
{extra}
"#,
        state = dir.join("state").display(),
        agent = agent.display(),
        dir = dir.display(),
    );
    let config = Config::parse(&text).unwrap();
    let base = Base {
        env: BTreeMap::from([("KBL_RUN".to_owned(), "r1".to_owned())]),
        tracker_url: "http://127.0.0.1:1".into(),
    };
    let env: EnvReader = Box::new(|name| match name {
        "PATH" => std::env::var("PATH").ok(),
        "VENDOR_KEY" => Some("vk".into()),
        "KBL_TRACKER_TOKEN" => Some("SUPERVISOR-SECRET".into()),
        _ => None,
    });
    Supervisor::new(
        fake.clone(),
        AgentName::new("sup").unwrap(),
        config,
        base,
        env,
    )
    .unwrap()
}

fn ready(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| json!({ "item": format!("i{i}"), "work": "fix", "tier": 1 }))
        .collect()
}

async fn until_reaped(sup: &Supervisor<Fake>, want: usize) {
    for _ in 0..200 {
        sup.round().await;
        let pool = sup.0.pool.lock().await;
        if pool.finished.len() + pool.failed.len() >= want {
            return;
        }
        drop(pool);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("workers did not end");
}

#[tokio::test]
async fn a_worker_gets_its_own_token_in_a_private_file_and_none_of_the_supervisors() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(2);
    let sup = setup(&dir, "", "0", "0", &fake);
    let reply = sup
        .start(2, json!({ "repo": "o/r" }), None, None)
        .await
        .unwrap();
    assert_eq!(reply["started"], json!(["sup-w1", "sup-w2"]));
    // Each reaping round also tops up: on a slow machine sup-w1 can end a round
    // before sup-w2 and, with items still ready, a third worker would start.
    fake.0.lock().unwrap().ready.clear();
    until_reaped(&sup, 2).await;

    let work = dir.join("work/sup-w1");
    let argv = std::fs::read_to_string(work.join("argv")).unwrap();
    let argv: Vec<&str> = argv.lines().collect();
    let config_path = dir.join("state/sup/sup-w1/mcp.json");
    assert_eq!(
        argv,
        [
            config_path.to_str().unwrap(),
            "--model",
            "small",
            "a b; rm -rf /",
            "sup-w1"
        ],
        "every element reaches the program as it is, with no shell between"
    );
    assert_eq!(
        std::fs::read_to_string(work.join("mode")).unwrap().trim(),
        "-rw-------"
    );
    let config: Value =
        serde_json::from_str(&std::fs::read_to_string(work.join("config.copy")).unwrap()).unwrap();
    let env = &config["mcpServers"]["kbl"]["env"];
    assert_eq!(config["mcpServers"]["kbl"]["command"], "/opt/kbl/kbl-mcp");
    assert_eq!(env["KBL_AGENT"], "sup-w1");
    assert_eq!(env["KBL_TRACKER_TOKEN"], "kblw_sup-w1");
    assert_eq!(env["KBL_RUN"], "r1");
    let filter: Value = serde_json::from_str(env["KBL_WORK_FILTER"].as_str().unwrap()).unwrap();
    assert_eq!(filter["repo"], "o/r");
    assert_eq!(
        filter["kinds"],
        json!(crate::procedures::kinds()),
        "a pool that names no kinds takes those it has procedures for"
    );
    assert!(
        filter["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "retro"),
        "a pool staffs the retro station too"
    );

    let proc_env = std::fs::read_to_string(work.join("env")).unwrap();
    assert!(proc_env.contains("VENDOR_KEY=vk"));
    assert!(!proc_env.contains("SUPERVISOR-SECRET"), "{proc_env}");
    assert!(!proc_env.contains("kblw_"), "the token is only in the file");
    assert!(
        !proc_env.lines().any(|l| l.starts_with("KBL_")),
        "{proc_env}"
    );
    // HOME is in the supervisor's environment but not in pass_env.
    assert!(
        !proc_env.lines().any(|l| l.starts_with("HOME=")),
        "{proc_env}"
    );

    // The config file holding the token is gone once the worker stops.
    assert!(!config_path.exists());
    let s = fake.0.lock().unwrap();
    assert_eq!(s.stopped, ["sup-w1", "sup-w2"]);
    assert_eq!(s.started[0]["vendor"], "fake");
    assert_eq!(s.started[0]["profile"], "fake");
    assert_eq!(s.started[0]["model"], "small");
}

#[tokio::test]
async fn the_fit_table_picks_each_launch_and_the_call_overrides_it() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = vec![
        json!({ "item": "a", "work": "fix", "tier": 0 }),
        json!({ "item": "b", "work": "triage", "tier": 2 }),
    ];
    let fit = "[[fit]]\ntiers = [0]\nprofile = \"fake\"\nmodel = \"opus\"\n";
    let sup = setup(&dir, fit, "0", "5", &fake);
    sup.start(2, json!({}), None, None).await.unwrap();
    {
        let s = fake.0.lock().unwrap();
        assert_eq!(s.started[0]["model"], "opus");
        assert_eq!(s.started[1]["model"], "small");
    }
    sup.stop(None, true).await.unwrap();
    sup.start(1, json!({}), None, Some("override".into()))
        .await
        .unwrap();
    assert_eq!(fake.0.lock().unwrap().started[2]["model"], "override");
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_fitted_worker_is_held_to_its_row_and_status_names_the_row() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = vec![
        json!({ "item": "a", "work": "fix", "tier": 2, "size": "XL" }),
        json!({ "item": "b", "work": "fix", "tier": 2, "size": "S" }),
    ];
    let fit = "[[fit]]\nsizes = [\"XL\"]\nprofile = \"fake\"\nmodel = \"opus\"\n";
    let sup = setup(&dir, fit, "0", "5", &fake);
    sup.start(2, json!({}), None, None).await.unwrap();
    let status = sup.status().await.unwrap();
    let fits: Vec<&Value> = status["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| &w["fit"])
        .collect();
    assert_eq!(fits, ["1", "default"]);
    let pool = sup.0.pool.lock().await;
    assert_eq!(
        pool.workers["sup-w1"].filter["fit_hold"],
        json!({ "row": { "sizes": ["XL"] }, "not": [] })
    );
    assert_eq!(
        pool.workers["sup-w2"].filter["fit_hold"],
        json!({ "row": null, "not": [{ "sizes": ["XL"] }] })
    );
    drop(pool);
    // A pool that names its profile is not held to a row.
    sup.stop(None, true).await.unwrap();
    sup.start(1, json!({}), Some("fake".into()), None)
        .await
        .unwrap();
    let pool = sup.0.pool.lock().await;
    assert!(pool.workers["sup-w3"].filter.get("fit_hold").is_none());
    assert_eq!(pool.workers["sup-w3"].fit, "pool");
}

#[tokio::test]
async fn an_idle_worker_waits_for_an_item_of_its_own_row_not_just_any() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = vec![json!({ "item": "a", "work": "fix", "size": "XL" })];
    let fit = "[[fit]]\nsizes = [\"XL\"]\nprofile = \"fake\"\nmodel = \"opus\"\n";
    let sup = setup(&dir, fit, "0", "30", &fake);
    sup.start(3, json!({}), None, None).await.unwrap();
    // The XL worker waits for the XL item; a second XL item gets its own worker.
    fake.0.lock().unwrap().ready = vec![
        json!({ "item": "a", "work": "fix", "size": "XL" }),
        json!({ "item": "b", "work": "fix", "size": "S" }),
    ];
    sup.round().await;
    let s = fake.0.lock().unwrap();
    assert_eq!(s.started.len(), 2);
    assert_eq!(s.started[1]["model"], "small");
}

#[tokio::test]
async fn idle_workers_held_to_a_row_with_no_work_make_room_for_another_rows_item() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = (0..3)
        .map(|i| json!({ "item": format!("x{i}"), "work": "fix", "size": "XL" }))
        .collect();
    let fit = "[[fit]]\nsizes = [\"XL\"]\nprofile = \"fake\"\nmodel = \"opus\"\n";
    let sup = setup(&dir, fit, "0", "30", &fake);
    sup.start(3, json!({}), None, None).await.unwrap();
    assert_eq!(fake.0.lock().unwrap().started.len(), 3);
    // The XL items are done and an S item arrives: all three workers are
    // held to the XL row and idle.
    fake.0.lock().unwrap().ready = vec![json!({ "item": "s1", "work": "fix", "size": "S" })];
    {
        let mut pool = sup.0.pool.lock().await;
        for r in pool.workers.values_mut() {
            r.started = Instant::now() - Duration::from_secs(60);
        }
    }
    sup.round().await;
    let s = fake.0.lock().unwrap();
    assert_eq!(s.started.len(), 4, "a worker is started for the S item");
    assert_eq!(s.started[3]["model"], "small");
    assert_eq!(s.stopped.len(), 1, "one idle XL worker made room");
}

#[tokio::test]
async fn a_one_item_worker_that_finished_between_rounds_is_stopped() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, "one_item = true\n", "0", "30", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    // It took and finished its item and reported done; no round saw a hold.
    fake.0.lock().unwrap().finished.push("sup-w1".into());
    sup.round().await;
    assert!(
        fake.0
            .lock()
            .unwrap()
            .stopped
            .contains(&"sup-w1".to_owned())
    );
    assert!(!sup.0.pool.lock().await.workers.contains_key("sup-w1"));
}

#[tokio::test]
async fn a_one_item_worker_is_stopped_once_it_lets_go_of_its_item() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, "one_item = true\n", "0", "30", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(
        sup.0.pool.lock().await.workers["sup-w1"].filter["one_item"],
        true
    );
    fake.0
        .lock()
        .unwrap()
        .holds
        .insert("sup-w1".into(), json!({ "item": "i0" }));
    sup.round().await;
    assert!(fake.0.lock().unwrap().stopped.is_empty(), "still working");
    fake.0.lock().unwrap().holds.remove("sup-w1");
    sup.round().await;
    assert_eq!(fake.0.lock().unwrap().stopped, ["sup-w1"]);
    let status = sup.status().await.unwrap();
    assert_eq!(status["finished"][0]["ended_by"], "one_item");
}

#[tokio::test]
async fn the_top_up_starts_no_more_workers_than_ready_items_or_the_cap() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(2);
    let sup = setup(&dir, "", "0", "30", &fake);
    let reply = sup.start(5, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"].as_array().unwrap().len(), 2);
    // Both are idle (no hold yet), so the same two ready items start nobody new.
    sup.round().await;
    assert_eq!(fake.0.lock().unwrap().started.len(), 2);
    // Once they hold their items and more work arrives, the pool grows to the cap.
    {
        let mut s = fake.0.lock().unwrap();
        s.holds.insert("sup-w1".into(), json!({ "item": "i0" }));
        s.holds.insert("sup-w2".into(), json!({ "item": "i1" }));
        s.ready = ready(10);
        s.cap = Some(4);
    }
    sup.round().await;
    let status = sup.status().await.unwrap();
    assert_eq!(status["workers"].as_array().unwrap().len(), 4);
    assert_eq!(status["queue"]["ready"], 10);
    assert_eq!(status["queue"]["by_kind"]["fix"], 10);
    assert_eq!(status["top_up"], "on");
    sup.stop(Some("sup-w3".into()), false).await.unwrap();
    assert_eq!(sup.0.pool.lock().await.target, 4);
    let stopped = sup.stop(None, true).await.unwrap();
    assert_eq!(stopped["stopped"].as_array().unwrap().len(), 3);
    assert_eq!(sup.status().await.unwrap()["top_up"], "off");
}

#[tokio::test]
async fn workers_that_keep_failing_pause_the_top_up() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(50);
    let sup = setup(&dir, "", "1", "0", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    until_reaped(&sup, 3).await;
    for _ in 0..5 {
        sup.round().await;
    }
    let status = sup.status().await.unwrap();
    assert_eq!(status["top_up"], "paused", "{status}");
    assert_eq!(status["failed"].as_array().unwrap().len(), 3);
    assert_eq!(
        fake.0.lock().unwrap().started.len(),
        3,
        "no launch after the pause"
    );
    // A second look shows no failures it already showed.
    assert_eq!(sup.status().await.unwrap()["failed"], json!([]));
}

#[tokio::test]
async fn a_heartbeat_names_the_workers_whose_process_is_running_and_no_other() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    // The worker sleeps, so its process is running at the first beat.
    let sup = setup(&dir, "", "0", "30", &fake);
    sup.beat().await;
    assert!(
        fake.0.lock().unwrap().alive.is_empty(),
        "no worker, no beat"
    );
    sup.start(1, json!({}), None, None).await.unwrap();
    sup.beat().await;
    assert_eq!(fake.0.lock().unwrap().alive, [json!(["sup-w1"])]);
    sup.stop(None, true).await.unwrap();
    sup.beat().await;
    assert_eq!(
        fake.0.lock().unwrap().alive.len(),
        1,
        "a stopped worker is not vouched for"
    );
}

#[tokio::test]
async fn a_worker_that_fails_fast_reports_the_last_line_of_its_log() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, "", "1", "0", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    until_reaped(&sup, 1).await;
    let status = sup.status().await.unwrap();
    assert_eq!(status["failed"][0]["exit"], 1, "{status}");
    assert_eq!(status["failed"][0]["last_log_line"], "Not logged in");
}

#[test]
fn the_log_line_is_the_last_nonblank_one_without_control_characters() {
    let dir = scratch();
    let log = dir.join("l.log");
    std::fs::write(&log, "first\nboom\x1b[31m red\x07\n\n  \n").unwrap();
    assert_eq!(last_log_line(&log).as_deref(), Some("boom[31m red"));
    std::fs::write(&log, "x".repeat(10_000)).unwrap();
    assert_eq!(last_log_line(&log).unwrap().len(), LOG_LINE_MAX);
    std::fs::write(&log, "").unwrap();
    assert_eq!(last_log_line(&log), None);
}

#[tokio::test]
async fn a_pause_from_refused_launches_says_why() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.ready = ready(50);
        s.refuse_start = Some(
            "refused: format: worker_started needs log format 21, this log is at 13; a person raises it with format_raised (see docs/upgrades.md#formats)",
        );
    }
    let sup = setup(&dir, "", "1", "0", &fake);
    sup.start(1, json!({}), None, None).await.ok();
    for _ in 0..5 {
        sup.round().await;
    }
    let status = sup.status().await.unwrap();
    assert_eq!(status["top_up"], "paused", "{status}");
    let why = status["paused_because"].as_str().unwrap();
    assert!(
        why.contains("needs log format 21") && why.contains("format_raised"),
        "{why}"
    );
}

#[tokio::test]
async fn workers_an_earlier_process_left_are_stopped_and_their_names_not_reused() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.left = vec!["sup-w1".into()];
        s.ready = ready(1);
    }
    let sup = setup(&dir, "", "0", "5", &fake);
    let reply = sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!(["sup-w2"]));
    assert_eq!(fake.0.lock().unwrap().stopped, ["sup-w1"]);
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_hook_gets_a_code_never_a_token_and_a_failed_hook_stops_its_worker() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    // Nothing listens on port 9, so the hook fails.
    let hook = "[profiles.cloud]\nkind = \"hook\"\nvendor = \"cloud\"\nurl = \"http://127.0.0.1:9/start\"\n";
    let sup = setup(&dir, hook, "0", "0", &fake);
    let reply = sup
        .start(1, json!({}), Some("cloud".into()), None)
        .await
        .unwrap();
    assert_eq!(reply["started"], json!([]));
    let s = fake.0.lock().unwrap();
    assert_eq!(s.started[0]["exchange"], true);
    assert_eq!(s.stopped, ["sup-w1"]);
}

/// A hook endpoint on loopback that answers every post with 200.
async fn hook_server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/start", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    url
}

#[tokio::test]
async fn a_hook_worker_that_finished_leaves_the_pool_and_is_replaced() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(3);
    let url = hook_server().await;
    let hook = format!("[profiles.cloud]\nkind = \"hook\"\nvendor = \"cloud\"\nurl = \"{url}\"\n");
    let sup = setup(&dir, &hook, "0", "0", &fake);
    let reply = sup
        .start(1, json!({}), Some("cloud".into()), None)
        .await
        .unwrap();
    assert_eq!(reply["started"], json!(["sup-w1"]));
    // Still live while the tracker shows it running: nothing to replace.
    sup.round().await;
    assert_eq!(live(&*sup.0.pool.lock().await), 1);
    assert_eq!(fake.0.lock().unwrap().started.len(), 1);

    fake.0.lock().unwrap().finished.push("sup-w1".into());
    sup.round().await;
    let status = sup.status().await.unwrap();
    assert_eq!(status["finished"][0]["worker"], "sup-w1");
    assert_eq!(status["finished"][0]["ended_by"], "worker");
    let names: Vec<_> = status["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["worker"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["sup-w2"], "the top-up replaced it");
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_hook_worker_stopped_elsewhere_is_reported_as_failed() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let url = hook_server().await;
    let hook = format!("[profiles.cloud]\nkind = \"hook\"\nvendor = \"cloud\"\nurl = \"{url}\"\n");
    let sup = setup(&dir, &hook, "0", "0", &fake);
    sup.start(1, json!({}), Some("cloud".into()), None)
        .await
        .unwrap();
    // A person stops it on the tracker.
    fake.0.lock().unwrap().stopped.push("sup-w1".into());
    sup.round().await;
    let pool = sup.0.pool.lock().await;
    assert!(!pool.workers.contains_key("sup-w1"));
    assert_eq!(pool.failed[0]["ended_by"], "stop");
}

#[tokio::test]
async fn the_state_dir_is_private() {
    let dir = scratch();
    let sup = setup(&dir, "", "0", "0", &Fake::default());
    let mode = std::fs::metadata(&sup.0.state_dir)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
}

#[tokio::test]
async fn a_start_whose_answer_was_lost_is_stopped_the_next_round() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.ready = ready(1);
        s.lose_start_reply = true;
    }
    let sup = setup(&dir, "", "0", "5", &fake);
    let reply = sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!([]));
    fake.0.lock().unwrap().lose_start_reply = false;
    sup.round().await;
    let first = fake.0.lock().unwrap().stopped.first().cloned();
    assert_eq!(first.as_deref(), Some("sup-w1"));
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_stop_refused_for_another_reason_is_kept_and_sent_again() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, "", "0", "30", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    fake.0.lock().unwrap().refuse_stop = Some("this call needs a valid token");
    let reply = sup.stop(None, true).await.unwrap();
    assert_eq!(reply["stop_pending"], json!(["sup-w1"]));
    fake.0.lock().unwrap().refuse_stop = Some("refused: bad_worker");
    sup.round().await;
    assert!(sup.0.pool.lock().await.workers.is_empty());
}

#[tokio::test]
async fn a_supervisor_name_too_long_for_worker_names_is_refused_at_start() {
    let dir = scratch();
    let config = Config::parse(&format!(
        "state_dir = \"{}\"\n[profiles.f]\nkind = \"command\"\nvendor = \"f\"\ncommand = [\"x\"]\n",
        dir.display()
    ))
    .unwrap();
    let base = Base {
        env: BTreeMap::new(),
        tracker_url: String::new(),
    };
    let long = AgentName::new("a".repeat(60)).unwrap();
    assert!(Supervisor::new(Fake::default(), long, config, base, Box::new(|_| None)).is_err());
}

const KBL_PROJECT: &str = "[project]\nsource = \"github\"\nrepo = \"GetFelix/KBL\"";

#[tokio::test]
async fn a_supervisor_bound_to_a_project_sends_it_and_keeps_its_pool_there() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, KBL_PROJECT, "0", "5", &fake);
    // A filter that names another repo is refused before anything starts.
    let err = sup
        .start(1, json!({ "repo": "GetFelix/felix" }), None, None)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("bound to github:GetFelix/KBL"),
        "{err}"
    );
    assert!(fake.0.lock().unwrap().started.is_empty());
    // An omitted repo means the project's, never every repo.
    sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(sup.0.pool.lock().await.filter["repo"], "GetFelix/KBL");
    let started = fake.0.lock().unwrap().started[0].clone();
    assert_eq!(
        started["project"],
        json!({ "source": "github", "repo": "GetFelix/KBL" })
    );
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn an_unbound_supervisor_sends_no_project() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let sup = setup(&dir, "", "0", "5", &fake);
    sup.start(1, json!({}), None, None).await.unwrap();
    assert!(fake.0.lock().unwrap().started[0]["project"].is_null());
    assert!(sup.0.pool.lock().await.filter.get("repo").is_none());
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_log_too_old_for_the_binding_pauses_the_pool_at_once_and_starts_nothing_unbound() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.ready = ready(3);
        s.refuse_start = Some(
            "format: worker_started needs log format 32, this log is at 31; a person raises it with format_raised (see docs/upgrades.md#formats)",
        );
    }
    let sup = setup(&dir, KBL_PROJECT, "0", "0", &fake);
    let reply = sup.start(3, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!([]));
    let pool = sup.0.pool.lock().await;
    let paused = pool.paused.as_deref().unwrap();
    assert!(
        paused.contains("bound to a project") && paused.contains("needs log format 32"),
        "{paused}"
    );
    // One refusal is enough: it is not retried as an ordinary failure.
    assert_eq!(pool.quick_failures, 0);
}

#[test]
fn a_project_must_name_a_repo_on_a_known_source() {
    for bad in [
        "[project]\nsource = \"jira\"\nrepo = \"GetFelix/KBL\"",
        "[project]\nsource = \"github\"\nrepo = \"KBL\"",
    ] {
        let text = format!(
            "default_profile = \"p\"\n[profiles.p]\nkind = \"command\"\nvendor = \"v\"\ncommand = [\"/bin/true\"]\n{bad}"
        );
        let err = Config::parse(&text).unwrap_err();
        assert!(format!("{err:#}").contains("project"), "{err:#}");
    }
}

#[tokio::test]
async fn a_pool_takes_only_kinds_it_has_a_procedure_for_and_says_what_it_leaves_out() {
    let dir = scratch();
    let fake = Fake::default();
    let sup = setup(&dir, "", "0", "5", &fake);
    let err = sup
        .start(1, json!({ "kinds": ["fix", "feature"] }), None, None)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("no work procedure for feature"),
        "{err}"
    );
    assert!(fake.0.lock().unwrap().started.is_empty());
    // A pool on fix alone leaves the triage out; a feature has no procedure at all.
    fake.0.lock().unwrap().ready = vec![
        json!({ "item": "f1", "work": "fix", "tier": 1 }),
        json!({ "item": "t1", "work": "triage", "tier": 1 }),
        json!({ "item": "s1", "work": "feature", "tier": 1 }),
    ];
    sup.start(1, json!({ "kinds": ["fix"] }), None, None)
        .await
        .unwrap();
    let status = sup.status().await.unwrap();
    assert_eq!(
        status["queue"]["excluded"],
        json!([
            { "kind": "feature", "ready": 1, "why": "there is no work procedure for feature work" },
            { "kind": "triage", "ready": 1, "why": "this pool's kinds leave it out" },
        ]),
        "{status}"
    );
    sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn a_procedure_that_does_not_load_pauses_the_pool_before_any_worker_starts() {
    let dir = scratch();
    let procs = dir.join("procedures");
    std::fs::create_dir_all(&procs).unwrap();
    std::fs::write(procs.join("fix.md"), "").unwrap();
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(2);
    let top = format!("procedures = \"{}\"", procs.display());
    let sup = setup_with(&dir, &top, "", "0", "5", &fake);
    let reply = sup.start(2, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!([]));
    {
        let pool = sup.0.pool.lock().await;
        let paused = pool.paused.as_deref().unwrap();
        assert!(
            paused.contains("procedures did not load") && paused.contains("empty"),
            "{paused}"
        );
        assert_eq!(
            pool.quick_failures, 0,
            "a broken file is not retried as a failed launch"
        );
    }
    assert!(
        fake.0.lock().unwrap().started.is_empty(),
        "no worker token was asked for"
    );
    // Fixed, the next start launches, and the worker is told where they are.
    std::fs::write(procs.join("fix.md"), "Our fix. Required result: a PR.").unwrap();
    sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(fake.0.lock().unwrap().started.len(), 1);
    sup.stop(None, true).await.unwrap();
}

#[test]
fn a_procedures_directory_must_be_absolute() {
    let text = "procedures = \"rel/dir\"\ndefault_profile = \"p\"\n[profiles.p]\nkind = \"command\"\nvendor = \"v\"\ncommand = [\"/bin/true\"]\n";
    let err = Config::parse(text).unwrap_err();
    assert!(format!("{err:#}").contains("absolute"), "{err:#}");
}

/// A request a person made on the dashboard: applied with the pool's own start
/// on the project's repo, answered once, and stopped by a request for 0. An
/// answer that was lost is sent again, and the pool is not started twice.
#[tokio::test]
async fn a_dashboard_request_starts_the_project_pool_and_a_lost_answer_starts_nothing_more() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.ready = ready(3);
        s.request = Some(json!({ "request": "r-1", "count": 2 }));
        s.lose_ack = true;
    }
    let sup = setup(&dir, KBL_PROJECT, "0", "5", &fake);
    sup.poll_requests().await;
    {
        let s = fake.0.lock().unwrap();
        assert_eq!(
            s.polls[0]["project"],
            json!({ "source": "github", "repo": "GetFelix/KBL" })
        );
        assert_eq!(s.started.len(), 2);
        assert_eq!(
            s.acks[0],
            json!({ "request": "r-1", "applied": true, "reason": null, "live": 2 })
        );
    }
    assert_eq!(sup.0.pool.lock().await.filter["repo"], "GetFelix/KBL");
    // The answer was lost: the next poll answers again and starts nobody.
    fake.0.lock().unwrap().lose_ack = false;
    sup.poll_requests().await;
    {
        let s = fake.0.lock().unwrap();
        assert_eq!(s.started.len(), 2, "a replay starts nothing");
        assert_eq!(s.acks.len(), 2);
        assert_eq!(s.acks[1], s.acks[0]);
        assert!(s.request.is_none());
    }
    // Nothing open: a poll reports the pool and applies nothing.
    sup.poll_requests().await;
    assert_eq!(fake.0.lock().unwrap().polls[2]["live"], 2);
    assert_eq!(fake.0.lock().unwrap().acks.len(), 2);
    // A request for 0 stops the pool.
    fake.0.lock().unwrap().request = Some(json!({ "request": "r-2", "count": 0 }));
    sup.poll_requests().await;
    let s = fake.0.lock().unwrap();
    assert_eq!(s.stopped.len(), 2);
    assert_eq!(s.acks[2]["applied"], true);
    assert_eq!(s.acks[2]["live"], 0);
}

/// A request the pool cannot apply is answered as refused, with why.
#[tokio::test]
async fn a_request_the_pool_cannot_apply_is_answered_with_why() {
    let dir = scratch();
    let fake = Fake::default();
    fake.0.lock().unwrap().request = Some(json!({ "request": "r-1", "count": 65 }));
    let sup = setup(&dir, KBL_PROJECT, "0", "5", &fake);
    sup.poll_requests().await;
    let s = fake.0.lock().unwrap();
    assert!(s.started.is_empty());
    assert_eq!(s.acks[0]["applied"], false);
    assert!(
        s.acks[0]["reason"]
            .as_str()
            .unwrap()
            .contains("count must be 1 to 64"),
        "{}",
        s.acks[0]
    );
}

/// A tracker without the pool routes refuses the poll; the supervisor applies
/// nothing and sends no answer. An unbound supervisor polls with no project.
#[tokio::test]
async fn a_tracker_without_pool_requests_changes_nothing() {
    let dir = scratch();
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.refuse_poll = true;
        s.request = Some(json!({ "request": "r-1", "count": 1 }));
        s.ready = ready(1);
    }
    let sup = setup(&dir, "", "0", "5", &fake);
    sup.poll_requests().await;
    {
        let s = fake.0.lock().unwrap();
        assert!(s.polls[0]["project"].is_null(), "unbound sends none");
        assert!(s.started.is_empty());
        assert!(s.acks.is_empty());
    }
    assert!(!sup.0.pool.lock().await.armed);
}

#[test]
fn a_review_pool_names_its_reviewer_tiers_and_its_workers_carry_them() {
    let err = Supervisor::<Fake>::held_to_kinds(json!({ "kinds": ["review"] })).unwrap_err();
    assert!(err.to_string().contains("review_tiers"), "{err}");
    let held =
        Supervisor::<Fake>::held_to_kinds(json!({ "kinds": ["review"], "review_tiers": ["deep"] }))
            .unwrap();
    assert_eq!(
        held["review_tiers"],
        json!(["deep"]),
        "the worker's filter keeps them"
    );
    // A pool on every kind takes reviews only when it names tiers, so it needs none.
    let all = Supervisor::<Fake>::held_to_kinds(json!({})).unwrap();
    assert!(all["kinds"].as_array().unwrap().contains(&json!("review")));
    let five = json!({ "review_tiers": ["a", "b", "c", "d", "e"] });
    assert!(Supervisor::<Fake>::held_to_kinds(five).is_err());
}

mod container;
