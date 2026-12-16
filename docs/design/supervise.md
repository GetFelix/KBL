# Supervise: one agent runs a pool of worker agents

An engineer asks one agent to "supervise 10 agents on Felix issues". That agent peeks at the queue, starts worker
agents of any vendor, and tops the pool up as workers finish. KBL stays non-agentic: `kbl-mcp` and the tracker never
call a model. They launch configured commands and apply configured tables; judgment stays with the agents.

Issue [#420](https://github.com/GetFelix/KBL/issues/420). This page is the design; what is built is marked.

## Records (format 21, built)

| Record | Written by | What the fold checks |
|---|---|---|
| `worker_started {worker, token_sha256, supervisor_token_sha256, vendor?, profile?, model?, project?, environment?}` | The supervisor's agent token | The writer is an agent and not itself a worker (one level). `worker` is `<supervisor>-<suffix>`, never used before. Both hashes are 64 hex digits; the worker's is unique. At most 64 live workers per supervisor. `project` is format 32; `environment` (format 39) is `{kind: "container", image, network}` with an image pinned by digest and a network that is `none` or a plain name other than `host`, or `{kind: "host"}` with neither ([environments](#environments-format-39-built)) |
| `worker_stopped {worker}` | The worker's supervisor, a person, or the tracker when the supervisor is gone | The worker is live. Its token stops working and its name is never reused |
| `worker_finished` (format 24) | The worker itself, with `sup` set | The writer is a live worker acting for its live supervisor. It ends the worker as a stop does, and the worker shows `finished` |
| `worker_alive {workers}` (format 26) | The supervisor's agent token | Every name is a live worker of the writer, and there are 1 to 64. All or none: one name that is not refused the note. Sets each worker's `alive_ms` |
| `released` with reason `supervisor_gone` | The tracker | The hold goes back and the try it used is given back. Written when a supervisor is gone, and also when a worker is stopped or finishes |
| `sup` on any record | The tracker, from the token | Set exactly when `by` is a live worker, and then it must be that worker's supervisor (`bad_worker` otherwise). Any record with `sup` is format 21 |

Every hold, step and decision a worker writes therefore names the worker (`by`) and its supervisor (`sup`). The
tracker keeps one hold per agent name, so a worker holds at most one item.

## Names and identity (built)

A worker's name is its supervisor's name, `-`, and a suffix of letters, digits and `_`, such as `w1-a`. Agent names
never contain `-`, so:

- No agent, existing or added later, can have a worker's name, and no worker can have an agent's. From format 21 the
  fold refuses an agent record under a name with a `-` unless it is that live worker writing for its supervisor.
- The part before the first `-` is the one supervisor a name can belong to: `w1_x-a` is `w1_x`'s, never `w1`'s.
- A stopped worker's name is never used again, by a worker or an agent.

A hold belongs to the name that took it, and only that name acts on it: not the supervisor, and not a sibling worker.

A worker is bound to its supervisor's identity, not just its name: `worker_started` logs the hash of the token the
supervisor called with. The worker's token works only while that name still has that token, in the token file or on
the org log. A supervisor that is removed and added again under the same name with a new token does not get its old
workers back.

## Token flow (built)

1. The supervisor's `kbl-mcp` calls `POST /v1/work/workers {worker, vendor?, profile?, model?}` with its own agent
   token.
2. The tracker checks its caps (`KBL_MAX_WORKERS` per supervisor, default 8; `KBL_MAX_TEAM_WORKERS` per team, default
   32), draws a 256-bit token, logs `worker_started` with its SHA-256 only, and returns the token once.
3. The token works once the record is on the log, and only while the worker is live and its supervisor still has the
   token it started the worker with. A restart rebuilds the token map from the log.
4. `POST /v1/work/workers/stop {worker}` logs `worker_stopped`; the token fails from then on, and the item the worker
   held goes back in the same call with `supervisor_gone`, so it costs no try and another agent can take it at once. If
   the tracker dies between the two writes, every sweep releases a stopped worker's hold.
5. When the supervisor goes (revoked, removed from the token file, or given another token), the tracker stops its
   workers for good: it logs `worker_stopped` for each, then releases each hold with `supervisor_gone`, which costs
   the item no try. Revoking an agent does this at once; otherwise each team checks every 5 seconds. While the org
   log cannot answer, nothing is stopped, since silence is not evidence that the supervisor is gone.

A supervisor that sees `replayed: true` on a start reply got a token it was already given once; it should stop that
worker and start one under a new name.

## Caps (built)

- A worker acts with its supervisor's grants (the token file's `grants` are looked up by the supervisor's name), so
  fanning out cannot reach a repo the supervisor cannot.
- Budgets in KBL are per root tree, so workers already draw from the same tree budgets as any agent. The supervisor's
  own cap is its worker count; cost per supervisor is derived from `sup` on the reports.
- Hard caps: per supervisor and per team in the tracker, and 64 per supervisor in the fold whatever the config says.

## Launch profiles (built)

The supervisor's `kbl-mcp` reads a TOML file named by `KBL_SUPERVISE_CONFIG`. Without it the `supervise_*` tools
answer that they are not set up. One entry per profile:

```toml
state_dir = "/var/lib/kbl/supervise"   # per-worker MCP configs and logs; default ~/.local/state/kbl/supervise
default_profile = "claude"
top_up_seconds = 30

[profiles.claude]
kind = "command"
vendor = "anthropic"
model = "sonnet"
command = ["claude", "-p", "Take work with work_next until there is none.", "--model", "{model}",
           "--mcp-config", "{mcp_config_path}", "--strict-mcp-config"]
mcp_config = "json"
workdir = "/work/{worker}"
pass_env = ["PATH", "HOME", "USER"]

[profiles.cloud]
kind = "hook"
vendor = "example"
url = "https://hooks.example/start"
hook_token_env = "CLOUD_HOOK_TOKEN"
```

- `project = { source = "github", repo = "GetFelix/KBL" }` binds every worker of this supervisor to one project
  (log [format 32](../upgrades.md#formats)). The tracker holds each worker to it on every claim, whatever filter the
  worker sends, so a worker with an empty queue stays idle instead of taking another project's work.
  `supervise_start` fills the pool's `repo` from it and refuses a filter for another repo. On a log below format 32
  the pool pauses and says so rather than start a worker unbound. For two projects, run two supervisors, each with
  its own name, token, `state_dir` and config; one supervisor's pool never moves to another project.
- Work procedures ([design](kbl-builds-kbl.md#deliver-skills-at-the-point-of-work)). Every worker gets `kbl-worker`
  and `kbl-escalate` as its MCP server's instructions, and its first claim carries them too for a host that does
  not read instructions. Each claim, fresh or resumed, carries the procedure for the item's kind: `kbl-triage`,
  `kbl-augment`, `kbl-fix`, `kbl-fix-check` for `fix_check` and `update_branch`, `kbl-review`, `kbl-fix-main`,
  `kbl-spec-update`, `kbl-rework`, `kbl-analysis`, `kbl-retro` for `retro` (format 40), `kbl-split`, `kbl-question`,
  `kbl-test` and `kbl-resume`, so
  every kind the tracker or the fold creates has one. Only `feature`, which is never handed out, has none. On a log at
  [format 33](../upgrades.md#formats) the `claimed` record names the procedure and the revision of its text, so a
  bad outcome can be rerun with the same instructions. A pool takes only those kinds: `supervise_start` with no
  `kinds` takes them all, and one that names another kind is refused. A review reaches only an agent that names
  its reviewer tier, so a pool takes reviews only with `review_tiers` (at most four, such as `["fast"]`), which every
  worker carries in its filter; a pool whose `kinds` name `review` without them is refused. `supervise_status` lists the ready work the
  pool leaves out, by kind, with why (`excluded`).
- `procedures = "/abs/dir"` replaces built-in procedures by file name (`kbl-worker.md`, `kbl-escalate.md`,
  `triage.md`, `augment.md`, `fix.md`, `fix-check.md`, `review.md`, `fix-main.md`, `spec-update.md`, `rework.md`,
  `analysis.md`, `retro.md`, `split.md`, `question.md`, `test.md`, `resume.md`); a file the directory lacks stays built in. It is read
  before every launch: a file that is unreadable, not UTF-8, empty or over 64 KiB pauses the pool before any
  worker starts, so no item spends a try, and `supervise_start` resumes it once the file is fixed. Whoever can
  write the directory instructs the pool's agents, so keep it as private as the config.
- `command` is an argv array, run without a shell. Its elements may hold `{model}`, `{worker}`, `{mcp_config_path}`
  and `{workdir}`; any other `{...}` is refused when the file is read, and the program (the first element) takes no
  placeholder. Every value is checked before it is filled in: the worker name by the tracker's name rules, the model
  against `A-Z a-z 0-9 . _ : / @ -` (never a leading `-`), the paths built by `kbl-mcp`. Item text never reaches a
  template.
- The worker process starts with an empty environment plus the names in `pass_env`, copied from the supervisor's. On macOS `claude` needs `USER` to read a saved login (or pass `ANTHROPIC_API_KEY`); a worker missing it exits with "Not logged in".
  `KBL_TRACKER_TOKEN`, `KBL_PERSON_TOKEN` and `KBL_FELIX_TOKEN` may not be listed, so the supervisor's tokens never
  reach a worker; no `KBL_` name may be listed at all. `set_env` adds fixed values, which may use `{worker}` and
  `{workdir}`. `git_identity = { name, email }` adds the four `GIT_AUTHOR_*` and `GIT_COMMITTER_*` variables (the email is checked at load, and `set_env` wins
  for any name both set), so a worker's commits do not fall back to the host's global identity. Vendor attribution is turned off in the vendor's own settings; see [the profile examples](../supervise-profiles.md). `mcp_config_file` writes the MCP config to a fixed place the vendor reads (with `{worker}` and
  `{workdir}`) instead of the state directory.
- The per-worker MCP config (`json`: `mcpServers.kbl`; `toml`: `mcp_servers.kbl`) starts `kbl-mcp` with
  `KBL_AGENT={worker}`, that worker's token, the run, the tracker and broker addresses, and the pool's filter as
  `KBL_WORK_FILTER`. It is written mode 600 in a mode 700 directory and removed when the worker stops. On Windows there is no mode: the
  file and its directory keep the ACL they inherit, which under the user's profile or temp directory is limited to that
  user, SYSTEM and administrators. A `state_dir` or `mcp_config_file` outside the profile, on a path with a broader
  ACL, is not made private by `kbl-mcp`; keep them under the profile. The worker's
  `kbl-mcp` applies `KBL_WORK_FILTER` to every `work_next` and `work_peek`, over whatever the agent asks for.
- Felix: an ID token source (`KBL_FELIX_ID_TOKEN_FILE` or `_COMMAND` with `KBL_FELIX_CONTROL_PLANE`) is passed by
  name. A fixed `KBL_FELIX_TOKEN` is copied into the worker's config only with `share_felix_token = true`.
- Output goes to `<state_dir>/<worker>/out.log`, never to the supervisor's stdout, which belongs to MCP.
- Each worker runs in a process group of its own, and a stop kills the group, so what the vendor's CLI started
  (its `kbl-mcp` among them) ends with it. On Windows the worker is put in a Job Object that kills its members when
  it is terminated or the last handle closes, so the tree also ends if the supervisor dies. A process the CLI starts
  in the instant between the spawn and the job assignment is not in the job. A stop is logged on the tracker first, so the token is dead before the
  kill; a stop the tracker refuses for any reason but `bad_worker` (already stopped) is sent again each round.
- `kind = "hook"` asks the tracker for a one-time code instead of a token and posts `{worker, code, tracker_url,
  vendor, profile, model, filter}` to the URL, with a bearer from `hook_token_env` if set. The hosted agent calls
  `POST /v1/work/workers/exchange {code}` once and gets the worker's token. A code works once and for 10 minutes,
  and lives only in the tracker's memory: after a restart it is gone, so that worker never connects and holds
  nothing until it is stopped. A hook that does not answer 2xx stops the worker at once. A hook worker counts as
  live until it ends (see below), and never as idle.
### Environments (format 39, built)

By default a command worker is a process on the supervisor's host: it shares the host's filesystem, network and
whatever the vendor's CLI can reach there. A profile's `environment` table runs it in a container instead:

```toml
[profiles.claude-box]
kind = "command"
vendor = "anthropic"
model = "sonnet"
workdir = "/work/{worker}"
command = ["claude", "-p", "Take work with work_next until there is none.", "--model", "{model}",
           "--mcp-config", "{mcp_config_path}", "--strict-mcp-config"]
pass_env = ["ANTHROPIC_API_KEY"]
set_env = { HOME = "{workdir}" }
environment = { kind = "container", image = "ghcr.io/acme/kbl-worker@sha256:<digest>", network = "kbl-egress", runtime = "docker" }
```

- `kind` is `host` (the default, today's behaviour exactly) or `container`. A host environment takes no other key.
  A hook profile takes no environment: a hosted agent runs wherever its host puts it.
- `image` is required for a container and must be pinned by digest: `name@sha256:<hex>`, `name:tag@sha256:<hex>`, or
  a local image id `sha256:<hex>`. A tag alone is refused when the config loads, since a tag can move under a running
  pool and the record would then name an image other than the one that ran.
- `network` is required for a container, with no default: `none` gives the container no network at all, which also
  cuts it off from the tracker, Felix and the vendor's model API, so a worker under `none` can only fail fast. The
  working setup is a network the operator makes (`docker network create --internal kbl-egress`, plus a gateway or
  proxy container on it) whose only routes are the tracker, the broker, the vendor's API and a package mirror. KBL runs
  no proxy and makes no network; it passes the name. `host` is refused, since it shares the host's network and its
  loopback. A name such as `bridge` gives the container ordinary outbound access.
- `runtime` is `docker` (default) or `podman`, found on the supervisor's `PATH`. The runtime's own process gets an
  empty environment plus `PATH`, `HOME`, `XDG_RUNTIME_DIR` and the runtime's connection and config variables
  (`DOCKER_HOST`, `DOCKER_CONFIG`, `CONTAINER_HOST` and the like), never the worker's.
- `mounts = [{ source, target?, writable? }]` adds host paths, read-only unless `writable = true`; `target` defaults to
  `source`. Sources must be absolute and plain (no `:`, `,`, `.` or `..`), and may not be `/`, a `.sock` file, or
  anything under `/run`, `/var/run`, `/proc`, `/sys`, `/dev` or `/var/lib/docker`, so no worker gets the runtime's
  socket. Nothing of the host's home is mounted unless listed.
- `kbl_mcp` names the `kbl-mcp` inside the image; without it the supervisor's own binary is mounted read-only at
  the same path, which works when the image's libc matches the host's.
- A container profile names its `workdir`, the one host directory the container writes to.

The supervisor builds the runtime's argv itself and starts it without a shell:

```
docker run --rm --init --name kbl-<worker> --label kbl.supervisor=<supervisor> --network <network>
  --cap-drop ALL --security-opt no-new-privileges --user <uid>:<gid>
  --volume <workdir>:<workdir> --volume <mcp config>:<mcp config>:ro --volume <kbl-mcp>:<kbl-mcp>:ro ...
  --workdir <workdir> --env-file <state_dir>/<worker>/container.env <image> <command...>
```

Podman gets `--userns keep-id` instead of `--user`. Paths keep their host names inside the container, so
`{workdir}` and `{mcp_config_path}` fill as they do on the host. The MCP config is mounted read-only unless it sits
under the workdir, and so are the Felix CA file, `KBL_FELIX_ID_TOKEN_FILE` and the `procedures` directory when set.
The container's environment is the env file alone: `pass_env`, `set_env` and `git_identity`, written mode 600 beside
the MCP config and removed when the worker stops. Values go in a file rather than on the argv, where any local user
could read them in the process list, and rather than through the runtime's own environment, where a worker's
`HOME` would move the runtime's own config and storage. A value with a line break cannot go in the file, so that
launch fails. Leave `PATH` out of `pass_env` for a container: the image sets its own.

Before it asks for a token, a container launch is refused, and the pool pauses, when the tracker or broker address
is on loopback (a container has its own) or the supervisor renews Felix tokens with `KBL_FELIX_ID_TOKEN_COMMAND`, a
program the container cannot run. On a log below format 39 the start is refused and the pool pauses rather than run
a worker isolated with nothing on the log to show it.

The runtime's client stays attached for the container's life, so the heartbeat and the reap watch it as they watch a
host process. A stop is logged on the tracker first, then `docker rm --force kbl-<worker>` ends the container,
running or not, and the client's process group is killed. A worker an earlier supervisor process left live is
stopped the same way on the next round, its container removed by name when the tracker lists a container profile
for it.

`worker_started` carries `environment: {kind, image, network}` for a container worker, which makes the record
format 39; a host worker sends none, so its record is unchanged. The fold keeps it on the worker,
`GET /v1/work/workers` and the page's `workers_json` list it, and `supervise_status` shows it per worker.

A provider beside `container`, such as NineLives environments that are kept warm and snapshotted between items, is
one more `kind` with its own launch and stop; the profile field, the record and the reads stay as they are.

### Hook workers that finish

A hosted worker has no process for `kbl-mcp` to watch, so it reports itself: it calls the `worker_finish` tool (or
`POST /v1/work/workers/finish` with its own token). The tracker logs `worker_finished`, kills the token and gives back
anything the worker still holds. That counts as abandoning it: the release carries `worker_finished` and spends the try, unlike a stop. On its next round the supervisor sees the worker ended on the tracker, drops it from the
pool, lists it under `finished` in `supervise_status`, and the top-up starts a replacement if ready work matches. A hook
worker a person or the tracker stopped is dropped the same way and listed under `failed`. Both count toward the pause
after 3 quick or failed ends in a row. A hosted worker that dies without calling it is still counted live until it is
stopped.

### Heartbeat

A worker's last tracker write says little: a long step, such as a build, goes minutes without one. So once a minute
`kbl-mcp` checks which command workers' processes are still running and records them with one `worker_alive`
(`POST /v1/work/workers/alive {workers}`). The tracker leaves out any name that is not the supervisor's live worker, so a
worker that ended since the check does not refuse the note, and writes nothing when none is left. A tracker below
format 26 refuses the call and the supervisor carries on. A hosted worker has no process to check, so it never gets one.

The dashboard reads the field and does not infer anything from it. A live worker whose last heartbeat is under 3 minutes
old shows `process running`, an older one `no heartbeat for 7 min`, and one with no heartbeat shows nothing. The same
words follow the holder on a card, a row and the item's Now line, next to `last tracker write 6 min ago`, so a long
quiet step reads as a running process and a dead supervisor or process reads as silence. A worker whose process ended is
stopped by its supervisor in the same round, so it shows Stopped, never silent.

### Dashboard

The dashboard's Workers dialog shows the group: each supervisor, the workers it started, and for each its state, launch
fields, age and hold (see the [dashboard README](../../dashboard/README.md)). It reads `worker_started`,
`worker_stopped`, `worker_finished`, `worker_alive` and the hold from the fold, nothing else. A hosted worker that died
without reporting shows Working or Idle until someone stops it; a command worker whose process ended is stopped by its
supervisor, and one whose supervisor went quiet shows `no heartbeat` ([heartbeat](#heartbeat)). A signed-in person can stop one worker or every live worker
of a supervisor; each stop is the same `POST /v1/work/workers/stop` a supervisor calls.

### Start from the dashboard

The Workers dialog starts with **Start agents**: the supervisors serving the shown project, each with its state and a
count. A supervisor is listed once it polls the tracker, which `kbl-mcp` does every 5 seconds
(`POST /v1/work/pools/poll`), sending its `[project]` binding and its pool. **Start** records a `pool_requested`
naming the supervisor and the count; the supervisor's next poll hands it back, and it applies it with its own
`supervise_start` on its pool's filter, profile and model, or on the project's repo when no pool runs. A count of 0 is
`supervise_stop` for every worker. The supervisor answers once with `pool_acknowledged`, applied with its live count
or refused with why, and keeps the answer, so one lost on the way is sent again and nothing starts twice. A request
names only a supervisor and a count: no command, profile or path leaves the browser, and a supervisor never takes a
request for a project other than its own.

The dialog shows **Requested**, then **Acknowledged**, then the counts: `Waiting for work (0/2 live)` when a target of
two has no ready work its project matches, since the pool starts a worker only for matching work, and
`Running (2/2 live, 1 busy)` once it does. A supervisor that has not polled for a minute is **Supervisor offline**,
with any request that waits for it. One supervisor and state directory per project keeps each project's pool its
own; a request to one never touches another's.

![The Workers dialog: two supervisors, a stop-all confirm, working, finished and stopped workers](../screenshots/dashboard-workers.png)

- A fake profile (`dev/fake-worker.mjs`, a scripted MCP client) runs the tests and CI without any vendor.

Example profiles for Claude Code, Codex CLI and GitHub Copilot CLI are in [supervise-profiles.md](../supervise-profiles.md).

## Fit (built)

`[[fit]]` rows map recorded fields to a profile and model, first match wins:

```toml
[[fit]]
tiers = [0, 1]
profile = "claude"
model = "opus"

[[fit]]
types = ["docs"]
profile = "codex"
```

A row may list `tiers`, `kinds`, `types`, `areas`, `sizes`, `needs` and `attempts`. Every field it lists must match (any
value of the list); `needs` matches when the item needs any of them. `attempts` is the try the next claim would be: 1 for
a first claim, 2 for the claim after a release, lapse or give-up (`work_peek` shows it as `attempt`), so
`attempts = [2]` sends a retry to a stronger model. A row without `model` uses the profile's. No match falls back to
`default_profile`. An item with no size, such as one imported with triage skipped, matches no row that lists `sizes` and
falls through to the rows below. A size in a row must be a plain word like `S` or `XL`; the config does not know the
team's vocabulary, so a size the team does not use simply never matches.

Triage records the size (`work_triage` with `size`, written as the item's class, which a person can change), so sizes
rows route on it. For each launch, the fit reads the next ready item in `work_peek` order that no launch in the same
round has taken, so `n` launches fit the first `n` ready items. `profile` and `model` on `supervise_start` override the
table for every launch of that pool. Each worker records vendor, profile and model, and `supervise_status` shows `fit`
for each: the 1-based row that picked it, `default` for the default profile, or `pool` when the call named the profile, and `held_to` shows the hold below.

### A worker keeps to its row

A worker loops on `work_next`, so a model picked for one item would otherwise take whatever comes next. The supervisor
therefore pins a `fit_hold` on each fitted worker: the items its own row matches, and none that an earlier row matches,
as first-match would route them (the default profile's worker takes what no row does). `work_next` and `work_peek` apply
it with the rest of the pinned filter, so the worker's `work_next` does not hand it an item another row claims. This is routing, not an enforcement boundary: the hold is a field of the request, not bound to the worker's token, so a worker that calls the tracker's API directly can leave it out. A pool started with
`profile` is not held to a row. An idle worker waits for the first ready item of its own row, so the top-up still starts
a worker for an item of another row; an idle worker whose row has had nothing ready for a round is stopped when another
row has ready work and the pool is full.

The alternative is `one_item = true` on a profile: its workers take one item and `work_next` refuses a second, and the
supervisor stops the worker once it lets go of the item (or once it reports itself done, which `work_next` does for it when asked for a second item), so the top-up launches the next with a fresh fit. That costs a
process start per item and routes exactly; the hold keeps one process across items and routes by row. Use `one_item` when
a vendor's start is cheap or items vary within a row.

## Triage by policy (built)

The fit table routes ready work to a profile; the tracker's triage policy decides what becomes ready without a person.
Both are rules over fields triage recorded, and neither calls a model. A policy rule accepts a finished triage whose
tier, area, size and needs match, writing `accepted` as the tracker with the rule's name; the item is then ready and
the fit table picks a worker for it. A triage that matched no rule stays in Needs you. See
[accepting routine triage by policy](../work-tracker.md#accepting-routine-triage-by-policy).

## Tools and top-up (built)

- `supervise_start {count, filter, profile?, model?}` sets the pool to `count` workers on `filter` (the narrowing
  fields of `work_next`, and `review_tiers`), starts up to `count` minus the live ones now, at most one per ready item, and turns the
  top-up on.
- `supervise_stop {worker}` stops one worker and lowers the pool by one; `{all: true}` stops every worker and turns
  the top-up off. A stop logs `worker_stopped` first, so the token dies before the process is killed.
- `supervise_status` shows the workers (with holds), the workers that finished (exit 0) or failed since the last
  call (a command worker that failed or ended within `min_run_seconds` also carries `last_log_line`, the last
  non-blank line of its `out.log`, at most 300 characters, so a "Not logged in" shows without opening the log), the queue shape (ready counts by kind and tier from `work_peek`), and the top-up state.
- Top-up: every `top_up_seconds` (5 to 3600), `kbl-mcp` reaps exited workers (stopping them on the tracker), then
  starts workers until the pool is full or there is no more ready work for them. It stops for the round on
  `worker_cap`, and pauses after 3 workers in a row fail or exit within `min_run_seconds` (default 30) of starting,
  or 3 launches in a row fail; `supervise_start` resumes it. A worker that holds nothing yet counts against the
  ready items, so a slow starter does not make the top-up start a second worker for the same item.
- Every round, a supervisor's `kbl-mcp` stops the live workers the tracker lists for it that its pool does not
  track: ones an earlier process left, or a start whose answer was lost. At most 8 workers start per round, so a
  round, which holds the pool, stays short even when hooks are slow.
