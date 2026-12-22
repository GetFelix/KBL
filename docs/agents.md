# Giving an agent its tools

`kbl-mcp` is the server an agent reaches Felix through. It speaks [MCP](https://modelcontextprotocol.io) over stdio, so
any MCP host can start it: Claude Code, the Claude Agent SDK, or a host from another vendor. One `kbl-mcp` process
serves one agent and holds that agent's Felix token (or the ID token it renews one from), so the agent can do on Felix only what its token allows.

`run_info` reports the run, the agent's name and the tenant, and the [task tools](#the-task-tools) post and work tasks.
On start it connects to the broker, and it exits with the broker's error if the token or address is wrong, so a host
sees a failed server instead of a list of tools that cannot work.

## Getting the binaries

Each [release](https://github.com/GetFelix/KBL/releases) carries `kbl-mcp`, `kbl-tool` and `kbl-ingest` for Linux (x86_64,
aarch64), macOS (aarch64, x86_64) and Windows (x86_64). Download the archive for your platform, verify it, and put the
binaries on your `PATH`. Each archive and `SHA256SUMS` carry a signed attestation of the release workflow that built
them; `gh attestation verify` (GitHub CLI 2.49 or later) checks it, and `SHA256SUMS` catches a corrupt download:

```bash
tag=v0.7.0   # the release you want
target=x86_64-unknown-linux-gnu   # or aarch64-unknown-linux-gnu, aarch64-apple-darwin, x86_64-apple-darwin
base=https://github.com/GetFelix/KBL/releases/download/$tag
curl -fLO "$base/kbl-$tag-$target.tar.gz" -O "$base/SHA256SUMS"
grep "kbl-$tag-$target.tar.gz" SHA256SUMS | shasum -a 256 -c   # on Linux sha256sum -c also works
gh attestation verify "kbl-$tag-$target.tar.gz" -R GetFelix/KBL
gh attestation verify SHA256SUMS -R GetFelix/KBL   # the checksums are attested too
tar -xzf "kbl-$tag-$target.tar.gz"
kbl-$tag-$target/kbl-mcp --help
install -m 755 kbl-$tag-$target/kbl-mcp kbl-$tag-$target/kbl-tool kbl-$tag-$target/kbl-ingest /usr/local/bin/   # or any directory on your PATH
```

On Windows, download `kbl-<tag>-x86_64-pc-windows-msvc.zip` and `SHA256SUMS`, then in PowerShell compare
`(Get-FileHash kbl-<tag>-x86_64-pc-windows-msvc.zip).Hash` with its line in `SHA256SUMS` and run
`Expand-Archive kbl-<tag>-x86_64-pc-windows-msvc.zip .`; `gh attestation verify kbl-<tag>-x86_64-pc-windows-msvc.zip -R GetFelix/KBL` works there too. The binaries themselves are not code-signed. If macOS refuses one that a
browser downloaded, run `xattr -d com.apple.quarantine` on it (`curl` downloads are not affected). To build from source instead, use `cargo build --release -p kbl-mcp -p kbl-tool -p kbl-ingest`.

With the [dev stack](dev-stack.md#running-felix-locally) running, build it and run the check that starts it the way a host would,
lists its tools and calls one:

```bash
cargo build -p kbl-mcp
node dev/check-mcp.mjs
```

## The task tools

A planner posts tasks and workers take them one at a time. Felix hands each task to one worker of the `workers` group
and to another if that worker goes quiet, so a task can be tried more than once but has one result.

| Tool | Does |
|---|---|
| `task_post` | Puts a task on the run's tasks stream and logs `task_posted`. A body over 4 KiB is stored as an artifact. An `id` you choose is refused if that task already has a result; posting the same id twice before it finishes makes two tasks and one result |
| `task_claim` | Takes the next task, waiting up to 30 seconds (10 by default), and logs `task_claimed`. A worker holds one task at a time |
| `task_complete` | Writes the result under the task's key in the results cache only if no result is there, then acknowledges the task, and warns in its reply if the acknowledgement fails (the result still stands). A first result logs `task_done`; a later one is kept as an artifact and logs `task_duplicate` |
| `task_release` | Hands the task back to the group now (`task_released`) |
| `task_give_up` | Dead-letters the task so it is not handed out again (`task_dead`) |

While a worker holds a task, `kbl-mcp` extends the claim every 30 seconds (it stands for 90), so a model call that
takes minutes keeps its task and a worker that dies loses it within 90 seconds. If Felix answers `stale_claim`, or
extensions fail for a full 90 seconds, `kbl-mcp` logs `task_claim_lost` and the agent's next task tool call says the
claim lapsed and drops the task, except `task_complete`, which still writes the result (only the first write to a task's key lands, so it is safe), never acknowledges the task, and warns that the claim had lapsed. After two failed extensions in a row the next call warns that the claim is at risk.

A worker restarted under the same name gets back the tasks its predecessor held, one per `task_claim` and ahead of new
work. Each counts as another attempt, and one whose claim lapses before it is claimed goes back to the whole group. A
task that already has a result is acknowledged and logged `task_duplicate` instead of being handed to the model. A task
delivered a third time is dead-lettered (`task_dead`) without reaching the model, since Felix's attempt limit is one
setting for the whole broker and a model task is too costly to try five times. A delivery the broker gives no attempt
count for is dead-lettered too, so the limit cannot fail quietly. `task_claim` never takes longer than the wait asked
for. Any operation Felix refuses is logged as `refused` and returned to the model as the tool's error.

A body or result over 1 MiB (1,048,576 bytes) is refused, because the format for splitting larger ones is not defined.

With the dev stack running, this starts a planner and five workers and runs a job, a poison task and a restart:

```bash
cargo build -p kbl-mcp -p kbl-tool
node dev/check-tasks.mjs
```

## Claude Code as a worker in a run

[dev/claude-code.mcp.json](../dev/claude-code.mcp.json) is the config that has Claude Code join a run as a worker.
It holds no secrets: Claude Code fills each `${VAR}` from its environment.

| Variable | What |
|---|---|
| `KBL_RUN` | The run to join |
| `KBL_AGENT` | The worker's name in the run, such as `w1` |
| `KBL_FELIX_TOKEN` | The worker's Felix token |
| `KBL_MCP` | The `kbl-mcp` binary (default: `kbl-mcp` on your `PATH`) |
| `KBL_FELIX_CA_FILE` | The broker's certificate (default: `dev/state/broker-cert.pem`, from the checkout) |
| `KBL_FELIX_BROKER` | The broker's address (default: `127.0.0.1:5000`) |

To try it on the [dev stack](dev-stack.md#running-felix-locally), from the checkout:

```bash
dev/up.sh
cargo build -p kbl-mcp -p kbl-tool
target/debug/kbl-tool run create demo --goal "Try Claude Code" --budget-usd 1 --workers 1

# No agent identities exist yet, so the tenant's administrator stands in for the worker.
field() { node -pe "JSON.parse(require('fs').readFileSync(0)).$1"; }
id=$(curl -fsS 'http://127.0.0.1:9400/token?sub=agents-admin&aud=kbl' | field id_token)
export KBL_FELIX_TOKEN=$(curl -fsS -X POST http://127.0.0.1:8443/v1/tenants/agents/token/exchange \
  -H "authorization: Bearer $id" -H 'content-type: application/json' -d '{"audience":"felix-broker"}' | field felix_token)

export KBL_RUN=demo KBL_AGENT=w1 KBL_MCP="$PWD/target/debug/kbl-mcp"
claude --mcp-config dev/claude-code.mcp.json --strict-mcp-config
```

Ask it to post a task with `task_post`, then to claim it with `task_claim` and finish it with `task_complete`.
The Felix token is not renewed; for a longer session, replace `KBL_FELIX_TOKEN` in a copy of the config with
`KBL_FELIX_ID_TOKEN_FILE` and `KBL_FELIX_CONTROL_PLANE`, which `kbl-mcp` renews it from.

`node dev/check-claude-code.mjs` checks this end to end: it posts a task, runs `claude -p` with that config and reads
the run's log to see that `w1` claimed the task and finished it with the right answer. It calls a model, so CI runs the
same check with a scripted stand-in for Claude Code.

## Running agents in a loop

A host such as Claude Code usually stops after one item unless it is told to keep going. This prompt makes it take
work until there is none:

```text
Use the kbl tools to take work, and keep going until there is none.
1. Call work_next. If it says nothing is ready, print KBL_QUEUE_EMPTY on a line of its own and stop.
2. Work the item the reply gives you until it is done or you have a question for a person: follow the rules in the reply, run its checks, and call work_complete. If you cannot finish it, call work_release with the reason.
3. Call work_next again.
Stop when nothing is ready or when you are asked to stop. Do not wait for more work to appear.
```

The `work_next` reply says the same in its `loop` field, so a host that was given no prompt still learns to call
`work_next` again after each item and to stop when the reply says nothing is ready. The field is reply text only; the
standing rules, the records and the log are unchanged.

`dev/agents.mjs` starts N such sessions. It makes no model calls: it runs the host you already have, once per session,
in a directory with its own `.mcp.json` that points at `kbl-mcp` with that session's tokens. Sessions run without a
terminal, so an agent asks a person only through `work_ask`; a question in the host's own chat would wait forever.

```bash
node dev/agents.mjs --run demo --tokens tokens.json --ca-file "$PWD/dev/state/broker-cert.pem" \
  --tracker-url http://127.0.0.1:8790
```

The tokens file names each session and its two tokens, one per agent. Prefer it to `--agent name=<felix>,<tracker>`,
which puts tokens in the process list. With teams on, `kbl-tool agent add <name>` mints a tracker token for a new
agent with one command, and the tracker accepts it at once; `agent list` and `agent revoke` go with it
([One agent token per session](work-tracker.md#one-agent-token-per-session)).

```json
{ "w1": { "felix": "<Felix token>", "tracker": "<tracker token>" },
  "w2": { "felix": "<Felix token>", "tracker": "<tracker token>" } }
```

| Flag | Does |
|---|---|
| `--sessions N` | Starts the first N agents in the file |
| `--host CMD` | Runs `CMD [--host-arg ...] <prompt>` instead of `claude -p <prompt> --mcp-config ...`. The `.mcp.json` path is in `KBL_MCP_CONFIG` and the directory is the working directory. Write an argument that starts with a dash as `--host-arg=-x` |
| `--restart-delay S` | Waits before starting a session that exited without saying the queue was empty (5) |
| `--max-restarts N` | Gives up on a session after N early exits in a row (10), so a missing host or a bad token does not loop forever; the launcher then exits 1 |
| `--idle-delay S` | Waits before a session that found nothing asks again while another session is still going (15). The wait doubles with each empty answer in a row and starts over after a session that ran for a minute or more or exited early |
| `--idle-max S` | Longest idle wait (300) |

A session that exits without printing `KBL_QUEUE_EMPTY` (a crash, a killed process, a host that ran out of context) is
started again, and the item it held goes to another session once its claim lapses (90 seconds by default). A session
that found nothing ready asks again after `--idle-delay`, then after twice that, up to `--idle-max`, while any other is
going, because that one may hold an item that will come back. Every ask starts a host and spends its tokens, so the
backoff keeps an idle session cheap. A launcher killed with SIGKILL leaves a private config directory in the temp
directory; the next launcher removes it. Ctrl-C stops every host and the launcher. The launcher ends by itself when every session has found
the queue empty. `node dev/check-agents.mjs` runs three sessions with a scripted stand-in for the host.

## Supervising a pool of workers

One agent can run a pool of worker agents of any vendor through its own `kbl-mcp`. Point `KBL_SUPERVISE_CONFIG` at a
TOML file of launch profiles (example profiles for Claude Code, Codex CLI and GitHub Copilot CLI are in
[docs/supervise-profiles.md](supervise-profiles.md)), and the agent gets three more tools:

| Tool | Does |
|---|---|
| `supervise_start {count, filter, profile?, model?}` | Keeps `count` workers on the work the filter matches, each with its own worker token, held to the filter. The profile and model come from the config's fit table unless given, and a fitted worker is held to its row |
| `supervise_stop {worker}` or `{all: true}` | Stops one worker, or every worker and the top-up |
| `supervise_status` | Workers and what each holds, who finished or failed since the last look (a worker that fails or exits at once also shows the last line of its log), ready counts by kind and tier, and the top-up state. Each worker shows `fit`, the row that picked its model (a row number, `default` or `pool`), and `held_to`, what it may take |

Set `git_identity` on a profile so workers commit as an identity you choose, and turn off the vendor's `Co-Authored-By` trailer (Claude Code: `--settings` with `{"attribution": false}`, v2.1.281+); see [commit identity](supervise-profiles.md#commit-identity-and-vendor-attribution).

A worker starts with only the environment names in its profile's `pass_env`. On macOS, Claude Code needs `USER` there to read its saved login, or an `ANTHROPIC_API_KEY`; otherwise workers exit with "Not logged in".

`kbl-mcp` makes no model calls: it runs the configured command, without a shell, or calls the configured hook, and
picks a profile by a fixed table. A timer tops the pool up while ready work matches. Stopping a worker gives back the
item it holds at once. A hosted (hook) worker has no process to watch, so it calls `worker_finish` when it is done: the
supervisor drops it from the pool and the top-up can replace it. `node dev/check-supervise.mjs`
runs a pool of scripted workers (`dev/fake-worker.mjs`) against the dev stack. See
[docs/design/supervise.md](design/supervise.md).

## Scripted agents

A scripted planner and workers make the same tool calls a model would, so a run needs no model key. A seed decides the
tasks and what happens to each: most are finished, some are handed back once and then finished, some are handed back
every time and dead-lettered, and some are given up at once. Which worker takes a task does not change its fate, so a seed
always ends every task the same way.

```bash
cargo build -p kbl-mcp -p kbl-tool
node dev/scripted.mjs --seed 2 --workers 3   # runs a job and checks each task ended as the seed says
node dev/check-scripted.mjs                  # runs one seed twice with different crews and compares
node --test dev/lib/script.test.mjs          # the seed rules, with no Felix
node dev/check-death.mjs                     # kills workers holding tasks, restarts one, and finishes a task twice
node dev/check-poison.mjs                    # a task that always fails and one that is given up are both task_dead
node dev/check-tracker-triage.mjs            # a scripted agent answers four triage items; a person acts on two (needs the tracker built too)
node dev/check-tracker-policy.mjs            # a policy file accepts routine triage by rule and leaves safety-tagged triage for a person (needs the tracker built too)
node dev/check-tracker-ingest.mjs            # kbl-ingest polls one issue from a stand-in GitHub again and again, and after losing its state, and imports it once
node dev/check-tracker-fix-check.mjs         # a red check on an agent's pull request becomes one claimable fix_check item, and a green head ends it
kbl-tool run log <run>                    # prints a run's log, one JSON record per line
```

The dev checks start the tracker with `KBL_REVIEW_LIMIT=0`. The tracker's own default is 3, which pauses new fix claims once three agent PRs are in review ([the review limit](work-tracker.md#the-review-limit)); a check that finishes many fixes would stall at it. A check that tests the limit passes its own value.

The death check kills a worker and lets a stalled claim lapse with a 2 second claim visibility so it finishes quickly, and restarts a worker under the default 90 seconds to show it does not wait for the claim to lapse.

To add it to Claude Code, put this in a project's `.mcp.json` (or use `claude mcp add`):

```json
{
  "mcpServers": {
    "felix": {
      "command": "/path/to/target/debug/kbl-mcp",
      "env": {
        "KBL_RUN": "demo",
        "KBL_AGENT": "w1",
        "KBL_FELIX_TOKEN": "<the agent's Felix token>",
        "KBL_FELIX_CA_FILE": "/path/to/dev/state/broker-cert.pem"
      }
    }
  }
}
```

Two variables are required, and one way to authenticate:

| Variable | What |
|---|---|
| `KBL_RUN` | The run the agent works in |
| `KBL_AGENT` | The agent's name in that run, such as `w1` |
| `KBL_FELIX_TOKEN` | The agent's Felix token for the broker, used as it is until it expires. It is read from the environment only, never from a flag, so it stays out of the process list |

A Felix token from a production control plane lasts 15 minutes, and a fixed one cannot be replaced while `kbl-mcp`
runs. To keep an agent working for longer, give it an ID token instead and let it renew its own Felix token. Leave
`KBL_FELIX_TOKEN` unset and set a control plane and one source for the ID token:

| Variable | What |
|---|---|
| `KBL_FELIX_CONTROL_PLANE` | The control plane's address, such as `https://felix.example.com`. Plain `http` is accepted only for this machine, because the ID token goes there as a bearer credential |
| `KBL_FELIX_ID_TOKEN_FILE` | A file holding the ID token. It must be mode 600 or 400. It is read again on every renewal, so whatever keeps the token fresh only has to rewrite the file |
| `KBL_FELIX_ID_TOKEN_COMMAND` | A command whose output is the ID token, run through `sh -c` on every renewal (`cmd /C` on Windows). Use it instead of the file when the host can mint one on demand |

The command is passed to `sh -c`, so its text shows in the process list while it runs: put no secret in it, and let it read one from a file or the environment. The mode check applies on Linux and macOS.

Set exactly one of the file and the command, and not `KBL_FELIX_TOKEN` as well. `kbl-mcp` trades the ID token at
`/v1/tenants/<tenant>/token/exchange` for a token for the broker when it starts, and again once two thirds of that
token's life has passed, whether or not the agent is busy. The Felix client keeps its publish and cache streams open
for the life of a connection, and a write the broker forwards to another broker carries the token its stream opened
with, so after each renewal `kbl-mcp` opens a new connection and switches to it
([felix issue 2736](https://github.com/GetFelix/felix/issues/2736)). A claim the agent holds keeps standing across the
switch: Felix ties an ack or an extension to the delivery, not to the connection. If a renewal fails (the control plane is down, the
ID token expired or was revoked), `kbl-mcp` keeps using the Felix token it has and tries again every few seconds. Once
that token expires too, calls that open a new stream fail and the error says the control plane refused the ID token.
Nothing prints a token, the control plane's answer or the command line, and the command's error output is
discarded.

The ID token itself must outlast the agent's work or be replaced in the file or by the command before then, since
`kbl-mcp` does not renew that.

The rest are the variables [`kbl-tool`](dev-stack.md#creating-a-run) uses, with the same defaults: `KBL_TENANT`,
`KBL_NAMESPACE`, `KBL_FELIX_BROKER`, `KBL_FELIX_BROKER_NAME` and `KBL_FELIX_CA_FILE`. The default for the
certificate file is relative to the host's working directory, so give an absolute path when a host starts the server.

Issuing a token per agent is not built yet, so for now `dev/check-mcp.mjs` asks the stand-in identity provider for the
administrator's. `node dev/check-renewal.mjs` starts a worker from an ID token file, renews its Felix token every second,
and checks a claim it holds survives.
