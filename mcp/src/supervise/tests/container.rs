//! Container workers against a stand-in runtime: a `docker` script on the
//! runtime's PATH that records each call, and whose `run` keeps going until
//! a `rm` for its container arrives, as a real container would.

use super::*;

const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The stand-in runtime. `$HOME` is the runtime's own variable, set here to
/// a scratch directory the calls are recorded in.
const RUNTIME: &str = r#"#!/bin/sh
d="$HOME"
case "$1" in
run)
  printf '%s\n' "$@" > "$d/run.argv"
  env > "$d/run.env"
  prev=""
  for a in "$@"; do
    [ "$prev" = "--env-file" ] && cp "$a" "$d/env.copy"
    prev="$a"
  done
  echo started
  i=0
  while [ ! -f "$d/rm.argv" ] && [ "$i" -lt 300 ]; do sleep 0.1; i=$((i+1)); done
  exit 137
  ;;
rm)
  printf '%s\n' "$@" > "$d/rm.argv"
  ;;
esac
"#;

struct Boxed {
    dir: PathBuf,
    /// Where the stand-in runtime records its calls.
    calls: PathBuf,
    sup: Supervisor<Fake>,
}

fn image() -> String {
    format!("ghcr.io/getfelix/kbl-worker:1.4@{DIGEST}")
}

fn boxed(fake: &Fake, tracker_url: &str, base_env: &[(&str, &str)]) -> Boxed {
    let dir = scratch();
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let runtime = bin.join("docker");
    std::fs::write(&runtime, RUNTIME).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
    let calls = dir.join("calls");
    std::fs::create_dir_all(&calls).unwrap();
    let text = format!(
        r#"
state_dir = "{state}"
kbl_mcp = "/opt/kbl/kbl-mcp"
default_profile = "boxed"
top_up_seconds = 5
[profiles.boxed]
kind = "command"
vendor = "fake"
model = "small"
command = ["claude", "-p", "a b; rm -rf /", "--mcp-config", "{{mcp_config_path}}", "{{worker}}"]
workdir = "{dir}/work/{{worker}}"
pass_env = ["VENDOR_KEY"]
set_env = {{ HOME = "{{workdir}}" }}
git_identity = {{ name = "Gabriel", email = "gabriel@example.com" }}
environment = {{ kind = "container", image = "{image}", network = "none", mounts = [{{ source = "{dir}/gitconfig", target = "/etc/gitconfig" }}] }}
"#,
        state = dir.join("state").display(),
        dir = dir.display(),
        image = image(),
    );
    let config = Config::parse(&text).unwrap();
    let mut env: BTreeMap<String, String> = BTreeMap::from([("KBL_RUN".into(), "r1".into())]);
    env.extend(
        base_env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    let base = Base {
        env,
        tracker_url: tracker_url.into(),
    };
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let home = calls.to_str().unwrap().to_owned();
    let reader: EnvReader = Box::new(move |name| match name {
        "PATH" => Some(path.clone()),
        "HOME" => Some(home.clone()),
        "VENDOR_KEY" => Some("vk".into()),
        "KBL_TRACKER_TOKEN" => Some("SUPERVISOR-SECRET".into()),
        _ => None,
    });
    let sup = Supervisor::new(
        fake.clone(),
        AgentName::new("sup").unwrap(),
        config,
        base,
        reader,
    )
    .unwrap();
    Boxed { dir, calls, sup }
}

/// Waits for the stand-in runtime to write `file`.
async fn written(calls: &Path, file: &str) -> String {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(calls.join(file))
            && !text.is_empty()
        {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the runtime never wrote {file}");
}

#[tokio::test]
async fn a_container_worker_starts_through_the_runtime_with_its_argv_and_no_shell() {
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let b = boxed(&fake, "https://tracker.test", &[]);
    let reply = b.sup.start(1, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!(["sup-w1"]));
    let argv = written(&b.calls, "run.argv").await;
    let argv: Vec<&str> = argv.lines().collect();
    let work = b.dir.join("work/sup-w1");
    let work = work.to_str().unwrap();
    let config = b.dir.join("state/sup/sup-w1/mcp.json");
    let config = config.to_str().unwrap();
    let env_file = b.dir.join("state/sup/sup-w1/container.env");
    let gitconfig = b.dir.join("gitconfig");
    let user = {
        use std::os::unix::fs::MetadataExt as _;
        let m = std::fs::metadata(b.dir.join("state/sup")).unwrap();
        format!("{}:{}", m.uid(), m.gid())
    };
    let image = image();
    let want: Vec<String> = [
        "run",
        "--rm",
        "--init",
        "--name",
        "kbl-sup-w1",
        "--label",
        "kbl.supervisor=sup",
        "--network",
        "none",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--user",
        &user,
        "--volume",
        &format!("{work}:{work}"),
        "--volume",
        &format!("{config}:{config}:ro"),
        "--volume",
        "/opt/kbl/kbl-mcp:/opt/kbl/kbl-mcp:ro",
        "--volume",
        &format!("{}:/etc/gitconfig:ro", gitconfig.display()),
        "--workdir",
        work,
        "--env-file",
        env_file.to_str().unwrap(),
        &image,
        "claude",
        "-p",
        "a b; rm -rf /",
        "--mcp-config",
        config,
        "sup-w1",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    assert_eq!(
        argv, want,
        "every element reaches the runtime as it is, with no shell between"
    );
    // The worker's variables reach the container through the env file only.
    let inside = written(&b.calls, "env.copy").await;
    assert!(inside.lines().any(|l| l == "VENDOR_KEY=vk"), "{inside}");
    assert!(
        inside.lines().any(|l| l == format!("HOME={work}")),
        "{inside}"
    );
    assert!(
        inside.lines().any(|l| l == "GIT_AUTHOR_NAME=Gabriel"),
        "{inside}"
    );
    assert!(
        !inside.contains("SUPERVISOR-SECRET") && !inside.contains("kblw_"),
        "{inside}"
    );
    assert!(!inside.lines().any(|l| l.starts_with("KBL_")), "{inside}");
    // The runtime's own process gets only its own variables, none of the worker's.
    let runtime_env = written(&b.calls, "run.env").await;
    assert!(!runtime_env.contains("VENDOR_KEY"), "{runtime_env}");
    assert!(!runtime_env.contains("SUPERVISOR-SECRET"), "{runtime_env}");
    assert!(!runtime_env.contains("GIT_AUTHOR"), "{runtime_env}");
    // The start recorded the environment, and status shows it.
    let started = fake.0.lock().unwrap().started[0].clone();
    assert_eq!(
        started["environment"],
        json!({ "kind": "container", "image": image, "network": "none" })
    );
    let status = b.sup.status().await.unwrap();
    assert_eq!(status["workers"][0]["environment"]["network"], "none");
    b.sup.stop(None, true).await.unwrap();
}

#[tokio::test]
async fn stopping_a_container_worker_removes_its_container_by_name() {
    let fake = Fake::default();
    fake.0.lock().unwrap().ready = ready(1);
    let b = boxed(&fake, "https://tracker.test", &[]);
    b.sup.start(1, json!({}), None, None).await.unwrap();
    written(&b.calls, "run.argv").await;
    // The runtime's client runs as long as the container does.
    b.sup.beat().await;
    assert_eq!(fake.0.lock().unwrap().alive, [json!(["sup-w1"])]);
    let env_file = b.dir.join("state/sup/sup-w1/container.env");
    assert!(env_file.exists());
    let reply = b.sup.stop(Some("sup-w1".into()), false).await.unwrap();
    assert_eq!(reply["stopped"], json!(["sup-w1"]));
    let rm = written(&b.calls, "rm.argv").await;
    assert_eq!(
        rm.lines().collect::<Vec<_>>(),
        ["rm", "--force", "kbl-sup-w1"]
    );
    assert_eq!(fake.0.lock().unwrap().stopped, ["sup-w1"]);
    assert!(!env_file.exists(), "the env file goes with the worker");
    assert!(!b.dir.join("state/sup/sup-w1/mcp.json").exists());
}

#[tokio::test]
async fn a_container_an_earlier_process_left_is_removed_with_its_worker() {
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.left = vec!["sup-w1".into()];
        s.left_profile = Some("boxed");
    }
    let b = boxed(&fake, "https://tracker.test", &[]);
    b.sup.start(1, json!({}), None, None).await.unwrap();
    let rm = written(&b.calls, "rm.argv").await;
    assert_eq!(
        rm.lines().collect::<Vec<_>>(),
        ["rm", "--force", "kbl-sup-w1"]
    );
    assert_eq!(fake.0.lock().unwrap().stopped, ["sup-w1"]);
}

#[tokio::test]
async fn a_log_too_old_for_the_environment_pauses_the_pool_and_starts_nothing() {
    let fake = Fake::default();
    {
        let mut s = fake.0.lock().unwrap();
        s.ready = ready(2);
        s.refuse_start = Some(
            "format: worker_started needs log format 39, this log is at 38; a person raises it with format_raised (see docs/upgrades.md#formats)",
        );
    }
    let b = boxed(&fake, "https://tracker.test", &[]);
    let reply = b.sup.start(2, json!({}), None, None).await.unwrap();
    assert_eq!(reply["started"], json!([]));
    let paused = b.sup.0.pool.lock().await.paused.clone().unwrap();
    assert!(
        paused.contains("in a container") && paused.contains("needs log format 39"),
        "{paused}"
    );
    assert!(!b.calls.join("run.argv").exists());
}

#[tokio::test]
async fn a_container_that_could_not_reach_the_tracker_or_renew_its_token_never_starts() {
    for (url, env, why) in [
        ("http://127.0.0.1:8080", vec![], "loopback"),
        (
            "https://tracker.test",
            vec![("KBL_FELIX_BROKER", "localhost:7000")],
            "loopback",
        ),
        (
            "https://tracker.test",
            vec![(
                "KBL_FELIX_ID_TOKEN_COMMAND",
                "gcloud auth print-identity-token",
            )],
            "KBL_FELIX_ID_TOKEN_COMMAND",
        ),
    ] {
        let fake = Fake::default();
        fake.0.lock().unwrap().ready = ready(1);
        let b = boxed(&fake, url, &env);
        let reply = b.sup.start(1, json!({}), None, None).await.unwrap();
        assert_eq!(reply["started"], json!([]), "{why}");
        let paused = b.sup.0.pool.lock().await.paused.clone().unwrap();
        assert!(paused.contains(why), "{paused}");
        assert!(
            fake.0.lock().unwrap().started.is_empty(),
            "no token is asked for"
        );
    }
}
