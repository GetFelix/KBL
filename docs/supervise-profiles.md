# Example launch profiles

These are examples for the supervisor's `KBL_SUPERVISE_CONFIG` (see [design/supervise.md](design/supervise.md)).
Vendors change their flags; check each one against the vendor's current docs before you use it. KBL assumes no
vendor: a profile is an argv array and an MCP config format, nothing more.

Every profile below runs without a shell. `{model}`, `{worker}`, `{mcp_config_path}` and `{workdir}` are the only
placeholders. The worker gets an empty environment plus `pass_env`, so list what the vendor's CLI needs to log in
(an API key variable, or `HOME` for a saved login). On macOS, `claude` also needs `USER` to read its saved login from
the Keychain; without it every worker exits within seconds with "Not logged in". Use `USER`, or `ANTHROPIC_API_KEY`
instead. Add `LOGNAME` or `TMPDIR` if a vendor's CLI asks for them.

## Commit identity and vendor attribution

A worker's commits carry whatever identity git finds, which on a laptop is the global one, often a work email. Some
vendor CLIs also add a `Co-Authored-By` trailer to commits and a "generated with" footer to pull requests. A target
repo's CLA check or contribution policy can reject both, and a supervised run of four PRs was closed for exactly that.

Set the identity per profile with `git_identity = { name, email }`. `kbl-mcp` turns it into `GIT_AUTHOR_NAME`,
`GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` and `GIT_COMMITTER_EMAIL` for that worker's process, and refuses an email that
is not one when the config loads. The same four names in `set_env` do the same by hand, and a `set_env` entry wins over
`git_identity` for the name it sets. Then turn the vendor's attribution off, as each section below shows. The worker's
`worker_started` record does not carry the identity (that would need a new tracker format), so keep it in the profile.

## Claude Code

```toml
[profiles.claude]
kind = "command"
vendor = "anthropic"
model = "sonnet"
mcp_config = "json"
workdir = "/work/{worker}"
pass_env = ["PATH", "HOME", "USER", "ANTHROPIC_API_KEY"]
git_identity = { name = "Your Name", email = "you@example.com" }
command = [
  "claude", "-p", "Take work with the kbl work_next tool and do it, until it hands you none.",
  "--model", "{model}",
  "--mcp-config", "{mcp_config_path}",
  "--strict-mcp-config",
  "--settings", "/work/claude-settings.json",
]
```

with `/work/claude-settings.json` holding

```json
{ "attribution": false }
```

`attribution: false` hides all attribution (commit trailer, pull request footer, session URL) and needs Claude Code
v2.1.281 or later. On older versions use the object form, where empty `commit` and `pr` strings hide each part:

```json
{ "attribution": { "commit": "", "pr": "", "sessionUrl": false } }
```

`includeCoAuthoredBy` is deprecated since v2.0.62 and is ignored once `attribution.commit` or `attribution.pr` is set,
so leave it out. See the [settings reference](https://code.claude.com/docs/en/settings-reference.md). `--settings` can
set any user-settings key, so keep that file to what the worker needs. Check the trailer of the first worker commit
once to confirm it is gone.

`--strict-mcp-config` keeps the worker to the one server in its config. Add `--allowedTools` for the tools the
worker may use without asking, as the Claude Code docs describe.

## Codex CLI

Codex reads MCP servers from `config.toml` under `CODEX_HOME`, so the profile writes the worker's config there.

```toml
[profiles.codex]
kind = "command"
vendor = "openai"
model = "gpt-5-codex"
mcp_config = "toml"
mcp_config_file = "{workdir}/.codex/config.toml"
workdir = "/work/{worker}"
set_env = { CODEX_HOME = "{workdir}/.codex" }
pass_env = ["PATH", "HOME", "USER", "OPENAI_API_KEY"]
command = [
  "codex", "exec", "--model", "{model}", "--cd", "{workdir}",
  "Take work with the kbl work_next tool and do it, until it hands you none.",
]
```

Add `git_identity` to this profile as in the Claude Code one. Codex CLI has no attribution setting this page could
verify; check its docs and a test commit before relying on it.

A separate `CODEX_HOME` also hides the saved login under `~/.codex`, so this example logs in with an API key.

Keep `mcp_config_file` out of anything the worker commits or pushes: the file holds the worker's token until the
worker stops. `.codex/` here sits beside the checkout, not inside it.

## GitHub Copilot CLI

```toml
[profiles.copilot]
kind = "command"
vendor = "github"
model = "claude-sonnet-4.5"
mcp_config = "json"
workdir = "/work/{worker}"
pass_env = ["PATH", "HOME", "USER", "GH_TOKEN"]
git_identity = { name = "Your Name", email = "you@example.com" }
command = [
  "copilot", "-p", "Take work with the kbl work_next tool and do it, until it hands you none.",
  "--model", "{model}",
  "--additional-mcp-config", "@{mcp_config_path}",
  "--allow-all-tools",
]
```

Copilot CLI's commit trailer and its switch to turn it off are not verified here; check its docs and a test commit.

## Claude Code in a container

The same worker in a container, so it sees only its workdir and the paths listed, and reaches only what its network
routes to ([environments](design/supervise.md#environments-format-39-built)). The tracker's log must be at format
39.

```toml
[profiles.claude-box]
kind = "command"
vendor = "anthropic"
model = "sonnet"
mcp_config = "json"
workdir = "/work/{worker}"
pass_env = ["ANTHROPIC_API_KEY"]
set_env = { HOME = "{workdir}/.home" }
git_identity = { name = "Your Name", email = "you@example.com" }
command = [
  "claude", "-p", "Take work with the kbl work_next tool and do it, until it hands you none.",
  "--model", "{model}",
  "--mcp-config", "{mcp_config_path}",
  "--strict-mcp-config",
  "--settings", "/etc/kbl/claude-settings.json",
]

[profiles.claude-box.environment]
kind = "container"
runtime = "docker"
image = "ghcr.io/acme/kbl-worker:2026.12@sha256:<64 hex digits>"
network = "kbl-egress"
mounts = [{ source = "/etc/kbl/claude-settings.json" }]
```

- The image carries `claude`, `git` and whatever the repo's checks need. Pin it by digest
  (`docker buildx imagetools inspect <image>` prints it); a tag alone is refused. `kbl_mcp = "/usr/local/bin/kbl-mcp"`
  in the environment table uses a `kbl-mcp` built into the image; without it the supervisor's own is mounted.
- `kbl-egress` is a network you make whose only way out is a gateway to the tracker, the Felix broker,
  `api.anthropic.com`, your git host and a package mirror. KBL does not make it and runs no proxy.
  `network = "none"` cuts the worker off from the tracker and the model too, so it only proves the image starts.
- The tracker and broker addresses the supervisor hands workers must be reachable from that network; loopback ones
  are refused for a container profile.
- `HOME` points into the workdir, so the CLI's own files stay with the worker and nothing of the host's home is
  seen. No saved login is mounted, so this logs in with an API key; to share a login, mount its directory
  explicitly, and writable only if the CLI must write to it.
- `PATH` is not passed: the image sets its own.
- The runtime's client runs as the supervisor user and the container runs as its uid and gid (Podman: `--userns
  keep-id`), so files in the workdir stay that user's. On an SELinux host the workdir may need a context the
  container can write; KBL adds no relabel option.

## A default fit table

Without `[[fit]]` rows every worker runs the default profile's model. This table spends the strongest model on work
that needs it and a small one on trivial work. Rows are tried in order and the first match wins, and a worker keeps to
the row that launched it ([Fit](design/supervise.md#fit-built)). It assumes the `claude` profile above, the team
vocabulary lists `XL` as a size, and triage sizes items with the rubric in `work_triage`.

| Work | Model |
|---|---|
| Size XL, or tier 0 fix, split and review | opus |
| A second or later try of any item | opus |
| Size L | sonnet |
| Size S docs | haiku |
| Everything else: S and M work, triage, augment, unsized items | sonnet (the default profile's model) |

```toml
default_profile = "claude"

[[fit]]
sizes = ["XL"]
profile = "claude"
model = "opus"

[[fit]]
tiers = [0]
kinds = ["fix", "split", "review"]
profile = "claude"
model = "opus"

[[fit]]
attempts = [2, 3, 4]
profile = "claude"
model = "opus"

[[fit]]
sizes = ["L"]
profile = "claude"
model = "sonnet"

[[fit]]
types = ["docs"]
sizes = ["S"]
profile = "claude"
model = "haiku"
```

Sonnet is both the strong and the mid model here. A team with another model between them adds a row for `L` with it.
Items triage did not size (imported with triage skipped, or older than the sizes) match no row that lists `sizes`, so
they fall through to the kind, tier and attempt rows and then to the default.

Two trade-offs. A worker held to a row idles when no item of its row is ready while others wait, so keep the rows few
and broad. If a vendor's process start is cheap and you want each item routed on its own, set `one_item = true` on the
profile: the worker takes one item and ends, and the top-up fits the next launch fresh.

## The fake profile

Tests and CI use a scripted MCP client instead of a vendor. It reads the worker's JSON config, starts the `kbl-mcp`
it names, completes the items `work_next` hands it, and exits when there are none.

```toml
[profiles.fake]
kind = "command"
vendor = "fake"
model = "scripted"
mcp_config = "json"
pass_env = ["PATH"]
set_env = { FAKE_WORKER_CONFIG_ROOT = "/path/to/state_dir" }
command = ["node", "dev/fake-worker.mjs", "{mcp_config_path}"]
```
