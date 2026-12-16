use super::*;

const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn container(network: &str) -> Environment {
    Environment {
        kind: EnvironmentKind::Container,
        image: Some(format!("ghcr.io/getfelix/kbl-worker:1.4@{DIGEST}")),
        network: Some(network.into()),
        runtime: Runtime::Docker,
        mounts: Vec::new(),
        kbl_mcp: None,
    }
}

#[test]
fn the_run_argv_is_one_element_a_value_with_the_command_after_the_image() {
    let env = container("none");
    let args = vec![
        "-p".to_owned(),
        "a b; rm -rf /".to_owned(),
        "--mcp-config".to_owned(),
        "/s/sup/sup-w1/mcp.json".to_owned(),
    ];
    let binds = [
        Bind::same(Path::new("/work/sup-w1"), true),
        Bind::same(Path::new("/s/sup/sup-w1/mcp.json"), false),
        Bind {
            source: "/home/me/.gitconfig".into(),
            target: "/etc/gitconfig".into(),
            writable: false,
        },
    ];
    let argv = run_argv(
        &env,
        &Run {
            supervisor: "sup",
            worker: "sup-w1",
            workdir: Path::new("/work/sup-w1"),
            env_file: Path::new("/s/sup/sup-w1/container.env"),
            binds: &binds,
            user: User::Id(1000, 1000),
            program: "claude",
            args: &args,
        },
    )
    .unwrap();
    let image = format!("ghcr.io/getfelix/kbl-worker:1.4@{DIGEST}");
    let want: Vec<&str> = vec![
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
        "1000:1000",
        "--volume",
        "/work/sup-w1:/work/sup-w1",
        "--volume",
        "/s/sup/sup-w1/mcp.json:/s/sup/sup-w1/mcp.json:ro",
        "--volume",
        "/home/me/.gitconfig:/etc/gitconfig:ro",
        "--workdir",
        "/work/sup-w1",
        "--env-file",
        "/s/sup/sup-w1/container.env",
        &image,
        "claude",
        "-p",
        "a b; rm -rf /",
        "--mcp-config",
        "/s/sup/sup-w1/mcp.json",
    ];
    assert_eq!(argv, want);
}

#[test]
fn podman_keeps_the_users_id_and_a_named_network_is_passed_as_given() {
    let mut env = container("kbl-mirror");
    env.runtime = Runtime::Podman;
    let argv = run_argv(
        &env,
        &Run {
            supervisor: "sup",
            worker: "sup-w2",
            workdir: Path::new("/work/sup-w2"),
            env_file: Path::new("/s/container.env"),
            binds: &[],
            user: User::KeepId,
            program: "codex",
            args: &[],
        },
    )
    .unwrap();
    let at = |flag: &str| argv[argv.iter().position(|a| a == flag).unwrap() + 1].clone();
    assert_eq!(at("--network"), "kbl-mirror");
    assert_eq!(at("--userns"), "keep-id");
    assert!(!argv.contains(&"--user".to_owned()));
    assert_eq!(Runtime::Podman.program(), "podman");
}

#[test]
fn a_path_with_a_separator_never_reaches_the_volume_flag() {
    let env = container("none");
    let err = run_argv(
        &env,
        &Run {
            supervisor: "sup",
            worker: "sup-w1",
            workdir: Path::new("/work/a:b"),
            env_file: Path::new("/s/container.env"),
            binds: &[],
            user: User::Image,
            program: "claude",
            args: &[],
        },
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("colon"), "{err:#}");
}

#[test]
fn the_stop_removes_the_container_by_name() {
    assert_eq!(stop_argv("sup-w1"), ["rm", "--force", "kbl-sup-w1"]);
}

#[test]
fn the_env_file_is_a_line_a_variable_and_refuses_a_line_break() {
    let vars = BTreeMap::from([
        ("A".to_owned(), "1 2".to_owned()),
        ("GIT_AUTHOR_NAME".to_owned(), "Gabriel".to_owned()),
    ]);
    assert_eq!(env_file(&vars).unwrap(), "A=1 2\nGIT_AUTHOR_NAME=Gabriel\n");
    let bad = BTreeMap::from([("A".to_owned(), "1\nB=2".to_owned())]);
    assert!(env_file(&bad).is_err());
}

#[test]
fn a_mount_source_is_never_a_socket_the_root_or_run() {
    for bad in [
        "/var/run/docker.sock",
        "/run/podman/podman.sock",
        "/run/user/1000",
        "/",
        "/home/me/agent.sock",
        "/proc/1",
        "relative/path",
        "/home/me/../../etc",
        "/a:b",
        "/a,b",
    ] {
        assert!(
            check_mount_path(Path::new(bad), "mount source").is_err(),
            "{bad}"
        );
    }
    check_mount_path(Path::new("/home/me/.claude"), "mount source").unwrap();
    // A target may sit anywhere in the container.
    check_mount_path(Path::new("/run/cache"), "mount target").unwrap();
}

#[test]
fn loopback_addresses_are_seen_as_loopback() {
    for addr in [
        "http://127.0.0.1:8080",
        "http://localhost:8080/x",
        "http://[::1]:9",
        "127.0.0.1:7000",
        "localhost:7000",
    ] {
        assert!(on_loopback(addr), "{addr}");
    }
    for addr in [
        "https://tracker.internal",
        "felix.internal:7000",
        "10.0.0.5:7000",
    ] {
        assert!(!on_loopback(addr), "{addr}");
    }
}

#[test]
fn only_a_container_is_recorded() {
    assert_eq!(
        container("none").record(),
        Some(json!({
            "kind": "container",
            "image": format!("ghcr.io/getfelix/kbl-worker:1.4@{DIGEST}"),
            "network": "none",
        }))
    );
    let host = Environment {
        kind: EnvironmentKind::Host,
        image: None,
        network: None,
        runtime: Runtime::Docker,
        mounts: Vec::new(),
        kbl_mcp: None,
    };
    assert_eq!(host.record(), None);
}
