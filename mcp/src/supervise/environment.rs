//! Where a command worker runs: as a process on the supervisor's host, as
//! before, or in a container that a container runtime starts. Either way the
//! supervisor launches the worker's process and nothing else; KBL runs no
//! model and no check itself. The runtime's argv is built here, never through
//! a shell, from values the config load checked.
//!
//! A new provider, such as a NineLives environment, is one more
//! [`EnvironmentKind`] with its own launch and stop, beside `container`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};
use kbl_core::work::{EnvironmentKind, image_is_pinned, network_name_ok};
use serde::Deserialize;
use serde_json::{Value, json};

/// The supervisor's variables the runtime's own CLI may need to reach its
/// daemon or its storage. They go to the runtime process only, never into
/// the container, whose environment is the env file alone.
pub(crate) const RUNTIME_ENV: [&str; 13] = [
    "PATH",
    "HOME",
    "XDG_RUNTIME_DIR",
    "DOCKER_HOST",
    "DOCKER_CONFIG",
    "DOCKER_CONTEXT",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "CONTAINER_HOST",
    "CONTAINER_CONNECTION",
    "CONTAINERS_CONF",
    "CONTAINERS_STORAGE_CONF",
    "REGISTRY_AUTH_FILE",
];

/// Most `mounts` one profile lists.
pub(crate) const MAX_MOUNTS: usize = 16;

/// Host paths no mount may name or reach into: the runtime's own sockets
/// live there, and a worker with one controls every container on the host.
const NO_MOUNT: [&str; 6] = [
    "/run",
    "/var/run",
    "/proc",
    "/sys",
    "/dev",
    "/var/lib/docker",
];

/// A profile's `environment` table, as the config file has it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Environment {
    #[serde(default = "host")]
    pub(crate) kind: EnvironmentKind,
    /// The image, pinned by digest: `name[:tag]@sha256:<hex>` or a local
    /// image id `sha256:<hex>`.
    pub(crate) image: Option<String>,
    /// `none`, or the name of a network the operator made. No default.
    pub(crate) network: Option<String>,
    #[serde(default)]
    pub(crate) runtime: Runtime,
    /// Host paths the container also sees, read-only unless `writable`.
    #[serde(default)]
    pub(crate) mounts: Vec<Mount>,
    /// Where `kbl-mcp` is inside the image. Without it the supervisor's own
    /// `kbl-mcp` is mounted read-only at the same path.
    pub(crate) kbl_mcp: Option<PathBuf>,
}

fn host() -> EnvironmentKind {
    EnvironmentKind::Host
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Runtime {
    #[default]
    Docker,
    Podman,
}

impl Runtime {
    /// The program, found on the runtime's `PATH`.
    pub(crate) fn program(self) -> &'static str {
        match self {
            Runtime::Docker => "docker",
            Runtime::Podman => "podman",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mount {
    pub(crate) source: PathBuf,
    /// Where the container sees it; the same path when left out.
    pub(crate) target: Option<PathBuf>,
    #[serde(default)]
    pub(crate) writable: bool,
}

/// One bind mount on the runtime's command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bind {
    pub(crate) source: PathBuf,
    pub(crate) target: PathBuf,
    pub(crate) writable: bool,
}

impl Bind {
    pub(crate) fn same(path: &Path, writable: bool) -> Self {
        Self {
            source: path.to_owned(),
            target: path.to_owned(),
            writable,
        }
    }
}

impl Environment {
    pub(crate) fn is_container(&self) -> bool {
        self.kind == EnvironmentKind::Container
    }

    pub(crate) fn check(&self) -> Result<()> {
        match self.kind {
            EnvironmentKind::Host => {
                if self.image.is_some()
                    || self.network.is_some()
                    || !self.mounts.is_empty()
                    || self.kbl_mcp.is_some()
                {
                    bail!(
                        "environment image, network, mounts and kbl_mcp are for kind = \"container\""
                    );
                }
            }
            EnvironmentKind::Container => {
                let Some(image) = &self.image else {
                    bail!("a container environment needs an image");
                };
                if !image_is_pinned(image) {
                    bail!(
                        "environment image {image:?} is not pinned: give it as name@sha256:<digest> (a tag may stay, as name:tag@sha256:<digest>), or a local image id sha256:<id>"
                    );
                }
                let Some(network) = &self.network else {
                    bail!(
                        "a container environment names its network: \"none\" for no network at all, or a network you made"
                    );
                };
                if !network_name_ok(network) {
                    bail!(
                        "environment network {network:?} must be \"none\" or a plain name of at most 64 of A-Z a-z 0-9 _ . - starting with a letter or digit, and not \"host\""
                    );
                }
                if self.mounts.len() > MAX_MOUNTS {
                    bail!("environment lists at most {MAX_MOUNTS} mounts");
                }
                for m in &self.mounts {
                    check_mount_path(&m.source, "mount source")?;
                    if let Some(t) = &m.target {
                        check_mount_path(t, "mount target")?;
                    }
                }
                if let Some(k) = &self.kbl_mcp {
                    check_mount_path(k, "environment kbl_mcp")?;
                }
            }
        }
        Ok(())
    }

    /// What `worker_started` records: none for the host, so a host worker's
    /// record needs no new log format.
    pub(crate) fn record(&self) -> Option<Value> {
        self.is_container()
            .then(|| json!({ "kind": "container", "image": self.image, "network": self.network }))
    }

    /// The profile's own mounts as binds.
    pub(crate) fn binds(&self) -> Vec<Bind> {
        self.mounts
            .iter()
            .map(|m| Bind {
                source: m.source.clone(),
                target: m.target.clone().unwrap_or_else(|| m.source.clone()),
                writable: m.writable,
            })
            .collect()
    }
}

/// A path a bind mount names: absolute and plain, with nothing the runtime's
/// `--volume` would read as a separator.
pub(crate) fn check_mount_path(p: &Path, what: &str) -> Result<()> {
    let Some(s) = p.to_str() else {
        bail!("{what} {} is not UTF-8", p.display());
    };
    // Container paths are POSIX paths whatever the host, so `/work/w1` is
    // absolute on a Windows supervisor too, where `Path::is_absolute` says no.
    if !s.starts_with('/') {
        bail!("{what} {s:?} must be an absolute path");
    }
    if s.contains([':', ',', '\0', '\n']) || s.chars().any(char::is_control) {
        bail!("{what} {s:?} may not hold a colon, a comma or a control character");
    }
    if p.components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bail!("{what} {s:?} may not hold . or .. parts");
    }
    if what == "mount source" {
        let reaches = |root: &str| p == Path::new(root) || p.starts_with(root);
        if p == Path::new("/") || NO_MOUNT.iter().any(|r| reaches(r)) {
            bail!(
                "{what} {s:?} is refused: a worker gets no host root, no runtime socket and no /run, /proc, /sys or /dev"
            );
        }
        if s.ends_with(".sock") {
            bail!("{what} {s:?} is refused: a worker gets no socket of the host's");
        }
    }
    Ok(())
}

/// The container's name, which the stop aims at.
pub(crate) fn container_name(worker: &str) -> String {
    format!("kbl-{worker}")
}

/// Who the container's processes run as, so the files they write in the
/// workdir stay the supervisor user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum User {
    /// `--user uid:gid`, for Docker.
    Id(u32, u32),
    /// `--userns keep-id`, for Podman, which maps the user itself.
    KeepId,
    /// Neither: the image's own user.
    Image,
}

/// What one container launch needs besides the profile.
pub(crate) struct Run<'a> {
    pub(crate) supervisor: &'a str,
    pub(crate) worker: &'a str,
    pub(crate) workdir: &'a Path,
    pub(crate) env_file: &'a Path,
    pub(crate) binds: &'a [Bind],
    pub(crate) user: User,
    pub(crate) program: &'a str,
    pub(crate) args: &'a [String],
}

/// The runtime's argv after its program: `run`, the container's settings,
/// the image, then the profile's command as given. Every value is one
/// element; the paths were checked for separators.
pub(crate) fn run_argv(env: &Environment, r: &Run<'_>) -> Result<Vec<String>> {
    let image = env.image.as_deref().expect("checked at load");
    let network = env.network.as_deref().expect("checked at load");
    let path = |p: &Path| -> Result<String> {
        check_mount_path(p, "path")?;
        Ok(p.to_str().expect("checked UTF-8").to_owned())
    };
    let mut argv: Vec<String> = [
        "run",
        "--rm",
        "--init",
        "--name",
        &container_name(r.worker),
        "--label",
        &format!("kbl.supervisor={}", r.supervisor),
        "--network",
        network,
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    match r.user {
        User::Id(uid, gid) => argv.extend(["--user".into(), format!("{uid}:{gid}")]),
        User::KeepId => argv.extend(["--userns".into(), "keep-id".into()]),
        User::Image => {}
    }
    for b in r.binds {
        let mut v = format!("{}:{}", path(&b.source)?, path(&b.target)?);
        if !b.writable {
            v.push_str(":ro");
        }
        argv.extend(["--volume".into(), v]);
    }
    argv.extend([
        "--workdir".into(),
        path(r.workdir)?,
        "--env-file".into(),
        path(r.env_file)?,
        image.to_owned(),
        r.program.to_owned(),
    ]);
    argv.extend(r.args.iter().cloned());
    Ok(argv)
}

/// The runtime's argv that ends the worker's container, running or not.
pub(crate) fn stop_argv(worker: &str) -> Vec<String> {
    vec!["rm".into(), "--force".into(), container_name(worker)]
}

/// The env file the runtime reads the container's environment from: one
/// `NAME=value` a line. A value the format cannot hold is refused.
pub(crate) fn env_file(vars: &BTreeMap<String, String>) -> Result<String> {
    let mut out = String::new();
    for (k, v) in vars {
        if v.contains(['\n', '\r', '\0']) {
            bail!("{k} holds a line break or a NUL, which a container's env file cannot carry");
        }
        out.push_str(k);
        out.push('=');
        out.push_str(v);
        out.push('\n');
    }
    Ok(out)
}

/// Whether a tracker or broker address is on this host's loopback, which a
/// container does not share.
pub(crate) fn on_loopback(addr: &str) -> bool {
    let host = match url::Url::parse(addr) {
        Ok(u) if u.host_str().is_some() => u.host_str().unwrap_or_default().to_owned(),
        _ => addr
            .rsplit_once(':')
            .map_or(addr, |(h, _)| h)
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned(),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests;
