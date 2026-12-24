# The quick start in detail

The [quick start](../README.md#quick-start) gets KBL running with one script and a few commands. This page has the
rest: what the stack is, signing in, following GitHub issues, running ingest on the host, pulling release images
instead of building, keeping an installation between starts, and what to check when something goes wrong.

## What the stack is

`dev/quickstart.sh` runs KBL on one machine: Felix, felix-gateway, the work tracker, the ingest worker and the dashboard, each in a
container built from this checkout. It is a local, single-user stack, **not a deployment**: the stand-in identity provider signs in anyone
who asks, the tracker speaks plain HTTP, and nothing keeps its data between starts. Every port is bound to `127.0.0.1`.
For a real deployment, see [self-hosting](self-hosting.md).

You need Git, curl, Node 22 or later, Rust 1.97 or later (to build `kbl-mcp`), and Docker (Compose v2) or Podman (with podman-compose 1.4 or later). The first start
builds the tracker and the dashboard from source and takes about 10 minutes (CI allows 15); later starts reuse the build cache.

The script waits for the tracker's `/healthz` and for the dashboard to reach it before it prints the link, and prints the
tracker log if that never happens. A fresh broker takes a few seconds to settle, and the tracker retries its setup calls
for up to two minutes meanwhile, so a few `retrying` lines in its log are normal. If the dashboard answers "The tracker
answered 502", check `docker compose -f dev/compose.yml --profile quickstart logs tracker` (or `podman compose`); the
dashboard looks the tracker up again by name, so a restarted tracker needs no dashboard restart.

The stack's work log starts at the format this build writes, so `supervise_start` and the other newer tools work with no
`format_raised` by hand. The script prints the log's format; a log carried over from an older build that is below it
gets the one command to raise it, as in [upgrading](upgrades.md#upgrade).

## Signing in

When the script finishes it prints the dashboard's address, `http://127.0.0.1:8081/`. Open it and press **Sign in with the
development IdP**, then choose `me`: the tracker signs you in through the stack's stand-in identity provider, as it would
through Entra ID, Keycloak or GitHub ([sign-in](design/sign-in.md)). It also prints the tracker address and, as
fallbacks for scripts, a read-only "view link" (its gateway token is in it, so keep it to yourself) and a "person token
for actions". Scripts keep using the person token; in the dashboard, signing in is enough for the accept, reject,
tier and close actions. Ports 8081, 8788 and 8790 must be free. Choose the engine with `CONTAINER_ENGINE=docker` or `podman`.

Signing in keeps no token in the page's storage: the tracker sets an HttpOnly cookie and the dashboard renews its short-lived token silently, so a reload or a new tab stays signed in until Sign out. The view link, a fallback, works once: the page removes the token from the address and keeps the session in that tab only (sessionStorage, cleared on sign-out and when the tab closes); a new tab needs a new link from `node dev/open-dashboard.mjs`. `.mcp.json` holds tokens and is in `.gitignore`.

## Connecting an agent

Build `kbl-mcp` on the host: it is the program Claude Code starts, so it runs outside the containers. Once a release
is tagged you can instead [download `kbl-mcp`](agents.md#getting-the-binaries) and pass its path to `dev/connect.mjs`
with `--mcp`, in place of the `cargo build` line.

`connect.mjs` writes the file with mode 600 (it holds the agent's tracker token) and with absolute paths, so any
directory works. The stack has agents `agent1` to `agent8`, one tracker token each. The agent's ID token goes in
`dev/state/agent1.id-token` (mode 600), and the config points `KBL_FELIX_ID_TOKEN_FILE` and
`KBL_FELIX_CONTROL_PLANE` at it, so `kbl-mcp` renews its Felix token by itself. The ID token lasts 24 hours: run
`node dev/connect.mjs agent1` again to write a new one, and the running `kbl-mcp` picks it up at its next renewal.
`--fixed-token` writes a Felix token into the config as `KBL_FELIX_TOKEN` instead; that one is not renewed, so after
24 hours run `connect.mjs` again and restart the host.

[Giving an agent its tools](agents.md) covers `kbl-mcp` itself, and [running agents in a loop](agents.md#running-agents-in-a-loop)
keeps a host taking work until there is none.

## Following GitHub issues from the start

Name the repositories, and the stack runs ingest beside the tracker:

```bash
KBL_INGEST_REPOS=OWNER/NAME,OWNER/OTHER dev/quickstart.sh
```

Every open issue of each repository arrives in Triage, where it waits for you: ingest runs in `propose` mode with no
label filter, so nothing is queued for agents until you choose. Open **Triage**, select the issues you want worked,
and press **Let agents triage** (a triage and an augment item for agents) or **Ready to fix** (accept as specified).
Each repository holds at most 500 open issues at a time (`KBL_INGEST_CAP` raises it); the rest wait upstream until some close. To narrow what is imported, set `KBL_INGEST_LABELS=a,b` (an issue needs every label listed). To have agents triage
what arrives without waiting for you, set `KBL_INGEST_MODE=admit`. See the [first import walkthrough](walkthroughs/first-import.md). The GitHub token is `GITHUB_TOKEN` when it is set, else `gh auth token` when
the GitHub CLI is signed in; it needs read access to those issues. The script copies it to `dev/state/github-token`
(mode 600, never printed, deleted by `dev/down.sh`) and mounts it read-only into the ingest container. Ingest runs
`kbl-ingest check` first, then polls; `dev/logs.sh ingest` shows both.

Without a token on the host the worker still starts and waits. Sign in, open Settings > Sources > Connections, choose
**Set access** on the `quickstart` connection and paste a GitHub token (a fine-grained token with read access to the
repositories' issues is enough). The page seals it in your browser to the worker's key, so the tracker only ever holds a
copy it cannot open, and the worker starts polling within a few seconds, with no restart. Until then the Sources page
says the worker has no access to the repository and what to do. Without `KBL_INGEST_REPOS` you add the repositories
on the same page. The quick start runs the tracker with teams on (`KBL_ORG_NAMESPACE=kbl`, with the organization's
log made by `dev/seed.mjs`), and the ingest worker is tracker-managed: its file names a group and no rules, and
`dev/up.sh` saves each repository in `KBL_INGEST_REPOS` as a source through the tracker. After you sign in as `me`,
Settings > Sources lists those sources and adds, pauses and removes them; `me` is in the stack's team and is an org
admin. A worker whose `ingest.json` has rules and a `tracker.group` would instead keep the team's sources closed to the
dashboard (`config_conflict`); `dev/ingest.mjs`, a worker on the host with no group, does not. The Sources view will replace the ingest variables
([design](design/sources.md)).

## Running ingest on the host

If you started the stack with `KBL_INGEST_REPOS`, ingest is already running
in a container. To run it on the host instead, with more filters, start the stack without `KBL_INGEST_REPOS` (two
workers would poll the same repositories). Ingest turns the issues carrying one label in one repository into work. Build it, then point it at a repository and a token file (or export `GITHUB_TOKEN`). The token needs read access to that repository's issues:

```bash
cargo build --release -p kbl-ingest
node dev/ingest.mjs --repo OWNER/NAME --token-file ~/.github-token --labels agent-ok
```

With the release binaries on your `PATH` there is nothing to build; skip the `cargo build`. To take a milestone
instead of a label, `node dev/ingest.mjs --repo OWNER/NAME --token-file ~/.github-token --milestone v0.8.0`.
Any filter other than `--labels` drops the `agent-ok` default (it applies only when you give no filter), and the
script prints the rule it will use before the check. `--labels ""` means no label filter.
It first runs `kbl-ingest check`, which tests the token and lists what the first poll would import without writing
anything, then keeps polling the local tracker until you press Ctrl-C. The issues appear in the dashboard's Ready
column. Add `--check-only` to stop after the check, or `--once` for a single poll. The config it writes is
`dev/state/ingest.json`. Narrow or change the filter with `--labels a,b` (all required), `--exclude-label x,y`,
`--milestone NAME`, `--cap N` (open roots at most) and `--mode propose` (see below). `--keep-config` runs the existing file as it is, for a config you
edited by hand.

What the mode means: `admit` imports each match as a root and queues its triage and augment work first, so agents
are handed that before any fix, and the root becomes ready to fix once a person accepts the triage. `propose` waits
for a person before anything is queued. A rule that sets `"triage": "skip"` (with `admit`) imports an issue that is already well specified straight to Ready to fix, with no triage or augment item. [Setting up ingest](ingest-setup.md) explains the rest.

To bring in issues from Azure DevOps or Jira as well, see
[Running the ingest worker](work-tracker.md#running-the-ingest-worker).

## Accepting routine triage by policy

To keep a person out of the routine decisions, give the tracker a triage policy (`KBL_TRIAGE_POLICY_FILE`): rules over what triage recorded, such as "tier 2 or 3, not replication, storage or safety review". The tracker accepts a finished triage that matches a rule, naming the rule on the record, and everything else stays in Needs you. A person can take any such acceptance back from the dashboard. See [accepting routine triage by policy](work-tracker.md#accepting-routine-triage-by-policy).

## Without building (no npm needed)

Once a release is tagged, its tracker and dashboard images are on ghcr.io, and
the stack can pull them instead of building (ingest runs from the tracker's image):

```bash
KBL_IMAGE_TAG=v0.7.0 dev/quickstart.sh
```

With `KBL_IMAGE_TAG` set, the script never builds. It refuses a checkout whose version differs from the tag
("check out v0.7.0, or unset KBL_IMAGE_TAG to build") and prints at the start whether it is pulling or building.
It also refuses a checkout whose stack runs another Felix release than the images need. The v0.7.0 images need
Felix 0.7, so run this from the v0.7.0 tag: a newer checkout that still reads version 0.7.0 is on Felix 0.8.

Download `kbl-mcp`, `kbl-tool` and `kbl-ingest` from the same release ([Getting the binaries](agents.md#getting-the-binaries)).
The images exist only after the first tag. The tracker, dashboard and every `dev/*.mjs` script need only Node and the
container engine, with no npm install.

## Keeping KBL between starts

The quick start forgets everything when it stops. For everyday use, `dev/local.sh` makes a named installation that
keeps its work log, control plane and tokens across stops, restarts of the machine and changes to the checkout:

```bash
dev/local.sh init                 # once: pinned to this checkout's release images
dev/local.sh init --build         # or: the tracker and dashboard built from this checkout now
dev/local.sh stop                 # keeps everything
dev/local.sh start                # the same team and log, and how far the tracker replayed it
dev/local.sh status
dev/local.sh reset --name default # deletes it, after you type its name
dev/local.sh upgrade --build      # or --tag vX.Y.Z: pause claims, drain, back up, switch the pins
dev/local.sh rollback             # back to the build before, if it reads the log's format
```

`init` without `--build` refuses when this checkout's release images need another Felix release than its stack
runs. That is the case between the move to Felix 0.8 and the first KBL release on it, so use `init --build` there,
or run `init` from the v0.7.0 tag to stay on Felix 0.7.

`--name N` picks another installation (default `default`). Its files live in `~/.local/share/kbl/N` (or
`$KBL_LOCAL_HOME/N`): a copy of the stack's compose files and scripts, so editing or switching branches in the checkout
does not change a running installation, and `stack/state` with its tokens (`tracker-tokens.json`), the tracker's
sign-in key and, with `KBL_INGEST_REPOS` set at `init`, the GitHub token. The control plane keeps its metadata in a
one-member Raft group on the volume `kbl-N_controlplane-data` and the broker its log on `kbl-N_felix-data`; only
`reset` removes them. An installation uses the quick start's ports, so stop one before starting the other.

`node dev/check-restart.mjs --name N` is the restart drill: on an installation of its own (it needs a log with no other
ready work) it leaves a question, a held item and a proposal, restarts the stack, and checks that each comes back
once.

`upgrade` pauses new claims and waits up to `--drain` seconds (default 300) for agents to finish what they hold; with
items still held it changes nothing unless you pass `--hand-off`, and then the new tracker hands each item back to its
agent. It records the running build and the log's format in `history.jsonl`, stops the tracker, backs `work.events` up
to `backups/` with `kbl-tool work export` (`kbl-tool` on the `PATH`, or `KBL_TOOL`), and starts the new pins. A build
from before this pause cannot pause claims, so upgrading from one needs `--hand-off`. `rollback` goes back to the build
before the last upgrade, but first compares the log's format with the one that build reads. Once a newer format has
been raised it refuses: going back would mean restoring a backup and discarding the work written since, which is left
to you ([upgrades.md](upgrades.md#go-back)). `node dev/check-local-upgrade.mjs --name N --to vX.Y.Z` is the
upgrade drill.

### Installations on Felix 0.7

`upgrade` switches the tracker and dashboard images and keeps the installation's Felix. Felix 0.8 cannot talk to 0.7
or read its data. `upgrade` compares the installation's Felix with what the target needs (`--build`: this checkout;
`--tag`: that release, where v0.7.0 and older need 0.7 or earlier) and changes nothing when they differ. So it
refuses `--build` from a Felix 0.8 checkout on a 0.7 installation, and `--tag v0.7.0` on a 0.8 one.

A 0.7 board cannot be moved to 0.8 yet. A backup taken on 0.7 does not restore into 0.8, where a new log starts at a
different offset ([#847](https://github.com/GetFelix/KBL/issues/847)). Stay on the current KBL release, v0.7.0, and
keep the installation's volumes. Do not `reset` it: that deletes the board.

## Troubleshooting

- **See what is running.** `dev/ps.sh` lists the containers and their state; `dev/logs.sh [service]` prints their logs
  (`FOLLOW=1 dev/logs.sh tracker` follows). Both use the engine `up.sh` chose.
- **Is the tracker up?** `curl http://127.0.0.1:8790/` names the service and its version and points to `/healthz`.
- **The dashboard says "Sign in to KBL".** Press Sign in and choose `me`. "That account is not a person in this team"
  means the email the IdP gave is not in the token file's `emails`. Without sign-in, `node dev/open-dashboard.mjs`
  prints a new view link.
- **"Viewing (read-only)" and the board is full.** The view link only reads. "Sign in to act" offers the IdP, and under
  "Advanced" takes the person token (printed with the link, or in `dev/state/tracker-tokens.json`).
- **`kbl-mcp` or `kbl-ingest` not found.** The scripts look at the flag, `KBL_MCP` / `KBL_INGEST`, `target/release`,
  `target/debug`, `~/.kbl/bin`, `dev/state/bin` and your `PATH`, in that order. Build the binary or put it in one of them.
- **A port is taken.** 8081, 8788 and 8790 must be free; `dev/down.sh` then `dev/quickstart.sh` starts clean.

- **Ingest imports nothing.** Settings > Sources says why at the top: no worker is running, or the worker has no
  access yet (paste a token under Connections > Set access), or no source is added. `dev/logs.sh ingest` shows the
  worker's side; a failed check names the repository or the token.

The tracker, ingest and the dashboard run as unprivileged users inside their containers, under both Docker and Podman.
The tracker and ingest start as root only long enough to read the token files the host owns, then drop to their own user.
