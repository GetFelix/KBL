# A work tracker for coding agents

It applies the Felix pieces in
[design.md](design.md) to a job that never ends: bugs arrive from an upstream
tracker, agents pick up the triage, and coding agents ask for the next piece
of work, fix it and hand it back.

**The tracker is not agentic.** KBL (Kanban By Log, pronounced Kibble) is a Felix-backed work tracker. It stores,
orders, hands out and displays work, and it makes no model calls and writes no
text. Every kind of judgement it shows (triage, augmentation, splits, answers,
fixes, redos) is a work item that an agent or a person completes. Agents from
any vendor take that work through `kbl-mcp`, and people guide it from the
dashboard. Anything a person adds (a redo, a note, a split, a question, a
priority change) becomes regular work or a record the tracker already keeps.
`kbl-mcp` and the dashboard make no model calls either.

## The problem

Bugs arrive in GitHub Issues, GitLab, Azure DevOps or Jira. Agents fix them, but three
things are missing:

- **Asking for the next piece of work.** An agent has no way to say "give me
  the most important item I can start now" and know nobody else got it.
- **Seeing the queue.** What is waiting, what is blocked, who holds what, and
  what an agent did with it.
- **Dependencies.** Item B cannot start until A is done. A large bug splits
  into chunks that run in order or in parallel.

People also need to add what they know about a bug, and agents need to read
it before they start.

## What it is

A service, `kbl-tracker`, with a REST API for people and tools and the same
operations as MCP tools in `kbl-mcp` for agents:

| Tool | Does |
|---|---|
| `work_next` | Claims the highest-priority ready item the agent can take, roots taking turns, optionally narrowed by kind, tier, repo or excluded roots. The reply carries the [standing rules](#standing-rules) in effect, the `target` repo (a triage or augment child takes it from its root) and a `loop` line telling the host to call `work_next` again after each item and to stop when nothing is ready. With `review_tiers` it also takes [reviews](#review-as-work) of those tiers |
| `work_peek` | Lists the next items `work_next` would hand out, in order, with their kind, tier and root. Claims nothing. Both take `kinds`, `tiers`, `repo` and `exclude_roots`; see [Choosing what to take](#choosing-what-to-take) |
| `work_extend` | Keeps the claim while the agent works (sent by `kbl-mcp` every 30 seconds), with the latest `usage` the agent gave; see [Usage as the claim goes](#usage-as-the-claim-goes) |
| `work_context` | Reads or adds context on an item. A read also returns the context entries of the item's ancestors up to the root, each labelled with `from`, and the `target` (source and repo) of the nearest ancestor that has one, because ingest writes `issue` and `intake` on the root. The agent still has to hold the item or its parent; it cannot read other roots. The reply is bounded by distinct entry keys per ancestor, times the ancestors, times 4 KiB of inline text each. When the item's repo has an architecture map, the read also carries `architecture`, the part of the map the work is in ([the architecture slice](#the-architecture-slice)), at most 16 KiB |
| `work_link` | Adds a dependency between items in one tree |
| `work_post` | Creates a child under the item the agent holds: `split`, `augment`, `question` or `test`. Anything else is a proposal, except `prerequisite`, which is work another repo must do first |
| `work_rules` | Reads the standing rules in effect for the held item. Read-only |
| `work_rulings` | For an item under a [feature](design/feature-spaces.md#the-claim-contract): reads the feature's current rulings with their text, the spec commit and the set's version. With `ack: true` it writes `rulings_seen`, so the item's built-on version moves up to the set it read. Refused for an item under no feature |
| `work_propose_ruling` | `{title, text, section?}` on the feature above the held item: proposes a ruling. It writes `ruling_proposed` as the agent, with the item and attempt it holds, and commits nothing; a decider accepts or rejects it in KBL, and no tool does either. `section` names the spec heading it is about, and the editor's margin places it there. At most 3 of the agent's proposals are open on one feature |
| `work_feature_finding` | `{text}`: leaves a `finding` on the thread of the feature above the held item, at most 5 an attempt, 20 per agent and 100 unresolved on the feature. It holds no light. `work_context` returns the feature's findings with the item's context |
| `work_docs` | For a held `analysis` item: reads the feature's linked docs with ingest's last summary of each, the rels by hand and derived, references to files no one linked, the items with their stages and doc links, the edges, the dismissals, the link proposals so far and `code_index` (per repo the call graph's commit in force or why the last read failed, the code links and the code overlaps). Paths, summaries, symbols and codes, never a file's text. Read-only |
| `work_propose_link` | `{item?, link, reason, docs?}` for a held `analysis` item: proposes a link on the feature above it. `link` is one of `{what: "edge", item, on}`, `{what: "item_doc", item, a, role, section?}`, `{what: "doc", doc_kind, repo, path, title}`, `{what: "doc_rel", from, to, rel}` or `{what: "item_code", item, repo, symbol}`; `reason` is at most 200 bytes and `docs` names at most 4 linked docs it rests on. It writes `analysis_proposed` as the agent and links nothing; a triager accepts or rejects it in KBL. At most 40 of the agent's proposals are open on one feature |
| `work_progress` | Records a plan, a branch or a PR. With `usage`, what each model used so far, `kbl-mcp` sends it with the claim's next extensions; with only `usage` nothing else is recorded |
| `work_ask` / `work_answer` | Asks a person a question, which parks the item in Needs you and, from format 14, frees the agent, with optional `options` and a `default`. Answers one, with `chosen` or free text, while holding a `question` item under it. See [Questions with choices](#questions-with-choices) |
| `work_complete` / `work_release` | Finishes the item or hands it back, with the `usage` each model used (see [Cost and spend](#cost-and-spend)). `work_complete` takes `runs`, see [Waiting on workflow runs](#waiting-on-workflow-runs). `work_release` takes `why`: `failed` (the default), `waits_on_person` or `waits_on_outside`; see [Questions and waits free the agent](#questions-and-waits-free-the-agent) |
| `decide`, `record_step`, `edit` | Record a decision, a command it ran, or a code change, on the item ([decision-replay.md](decision-replay.md#what-gets-recorded)). A fix's decision can carry a revert check |
| `work_triage` | Answers the triage item the agent holds with a proposal for the item under triage: `tier` and `why`, a `size` (the tool's rubric: S one file, M a few files in one crate, L several crates, a format, concurrency, durability or a security boundary, XL needs design or a split; the sizes a team accepts are its vocabulary's, S, M and L by default), an optional `duplicate_of`, `depends_on`, `related` and `split`, or `unclear`. Work the item needs from another repo is posted first, with `work_post`. See [Kinds of work](#kinds-of-work) |
| `work_finding`, `work_verdict` | Record a finding of the review the agent holds, and end a final review with a recommendation. See [Review as work](#review-as-work) |
| `work_select` | End a select review with the contender its root goes on from. See [Best of N](#best-of-n) |
| `work_scenarios`, `work_scenario_result` | For the holder of a verify review: read the root's holdout scenarios with their text, and record `passed`, `failed` or `unknown` for one on the verify item's head. See [Holdout scenarios](#holdout-scenarios) |
| `work_retro_propose` | For the holder of a `retro` item: propose one change, `rules` text, a new `check` with an optional CI check, or a `procedure` edit, with `why` and the offsets of the signals it rests on. A person accepts or rejects it. See [Retro](#retro) |
| `supervise_start`, `supervise_stop`, `supervise_status` | Run a pool of worker agents from launch profiles, top it up on a timer, and show it. Only with `KBL_SUPERVISE_CONFIG`; see [supervise](design/supervise.md) |

Every `kbl-mcp` work tool, claiming included, calls the tracker over REST
with the agent's own token. The tracker checks the token, does the Felix work
itself and logs it in the same step, so an agent never touches the work
streams or keys. `work_next` polls the ready streams' consumer group as a
member named after the agent; `work_extend`, `work_complete` and
`work_release` extend, ack or nack that delivery. A claim is never held
without a `claimed` record, and an item is never acked before its `done`
record is written. An agent that dies stops extending, its claim lapses, and
the group hands the item to another agent.

The agent named on each record is the one the tracker authenticated. Felix
records the tracker as the publisher of every `work.events` record, so the
agent's identity is the tracker's attestation, written into the record.

An ingest worker pulls new and changed items from GitHub, GitLab, ADO or Jira. For each
root it posts one triage item and one augment item, once. Triaging again is a
person's action. People edit any record through REST or the viewer.

```mermaid
flowchart LR
    subgraph Sources
        GH[GitHub]
        GL[GitLab]
        ADO[Azure DevOps]
        JIRA[Jira]
        P[People, in the dashboard]
    end
    subgraph Agents
        A1[Agent + kbl-mcp]
        A2[Agent + kbl-mcp]
    end
    subgraph KBL
        T[Tracker]
    end
    subgraph Felix
        WE[(work.events)]
        RD[(work.ready.p0 to p3<br/>one consumer group)]
        KV[(item and budget keys)]
    end
    D[Dashboard]
    GH --> T
    GL --> T
    ADO --> T
    JIRA --> T
    P --> T
    A1 <--> T
    A2 <--> T
    T -- every change --> WE
    T -- ready items --> RD
    RD -- claims, as a member per agent --> T
    T --> KV
    WE -- fold --> D
```

Everything goes through the tracker: imports, people's actions and every
agent call. It is the only writer of `work.events`, the ready streams and the
keys, and the dashboard is a fold of `work.events`.

```mermaid
sequenceDiagram
    participant A as Agent (kbl-mcp)
    participant T as Tracker
    participant G as Ready streams (consumer group)
    participant L as work.events
    A->>T: work_next (agent token)
    T->>G: poll as member "agent"
    G-->>T: item, 90 s visibility
    T->>L: claimed
    T-->>A: item
    loop every 30 s while working
        A->>T: work_extend
        T->>G: extend
    end
    A->>T: work_complete
    T->>L: done
    T->>G: ack
    Note over A,G: An agent that stops extending loses the claim after 90 s and the group hands the item to another agent.
```

### Running the tracker

`kbl-tracker` signs in to Felix as its own principal, creates `work.events`,
`work.ready.p0` to `p3`, `work.review.r0` to `r3` and the consumer group on each if
they are not there, and folds `work.events` from the start before it
serves. It appends a record only when the fold accepts it, so a refused call
leaves no trace in the log.

**The fold to an offset.** `kbl_core::work_fold::fold_to(log, n)` is the state
after every record at an offset up to `n`: items, claims, decisions and refusals,
as the tracker held them when it had applied that record. Offsets that hold no
record are not in the list it is given. A Raft shard burns one when a
conditional publish is refused, so `n` at a blank is the state at the last
record before it. `Snapshots` keeps a copy of the state every 2,000 records
(records, not offsets) so a fold to a late offset starts near it. A snapshot is
only a cache: it is used after a hash over every record it covers, chained
from the previous snapshot's, is checked against the log, with its record count
and its fold revision against the build. An edit to any earlier record fails
it, and one that fails is skipped and rebuilt by `refresh`, so a missing or
stale one costs time and never changes the answer. A snapshot also keeps the
waiting-proposal counts, the human-wait record and the item fields that a
state's wire form leaves out, so a restored state answers budget and wait questions exactly as a
fold would. A test folds a log once, records the state at every offset,
and checks `fold_to` at each one, with and without snapshots, blanks included.

#### What Felix must guarantee

The tracker needs a record Felix acknowledged on `work.events` to stay at its
offset. Its checks look at where the log ends: a resume or an extend compares
the log's tip with the end of its state, and every append is conditional on
that offset. If a failover cut an acknowledged record and another writer
filled the offset again, the log would end where the tracker expects, and it
could hand an agent a claim that another agent now holds.

So `work.events` must be acknowledged only once a quorum holds it:

- a durable stream with `consistency: Quorum`, or one on Felix's per-shard
  Raft engine, where an ack is a Raft commit;
- or a durable stream with `replication_factor: 1`. With one copy there is no
  failover: Felix keeps the shard unplaced while its broker is down. This
  relies on the broker not losing an acknowledged record when it restarts, so
  run it with `FELIX_ACK_ON_COMMIT=true` and `FELIX_DURABLE_FSYNC_MODE=on_commit`
  (the dev stack does), and do not abandon the shard's log.

With one copy, the reliance also covers a record Felix never acknowledged:
it must not become readable and then vanish. That holds under fsync
`on_commit`, where a record is readable only once it is on disk.

At start the tracker reads `work.events` from the control plane and refuses
to start unless it is durable and either `Quorum` or one copy; a missing
replication factor is refused, not read as one copy. It reads the settings
again on every rebuild of its state, because a stream can be changed or
recreated while the tracker runs. If they no longer hold, the rebuild fails,
the state stays stale and every call is refused with an error that names the
settings, until the stream is fixed. The tracker keeps running rather than
exiting, so it serves again once the stream is fixed. The control plane does not show the shard engine or the
broker's ack and fsync settings
([felix#2735](https://github.com/GetFelix/felix/issues/2735)), so a stream on
Raft with more than one copy must still be `Quorum`, and fsync on a single copy
is up to whoever runs the broker.

The tracker also assumes a read of the log's tip shows every acknowledged
write. Felix does not promise that once reads need no leader lease: a deposed
`Quorum` leader can still serve a read that shows less
([felix#2735](https://github.com/GetFelix/felix/issues/2735) asks for a
read that reflects every acknowledged write). The cost is that a resumed or
extended claim can be reported live briefly after its hold ended. That is
wasted agent work and never two holders, because every claim is conditional on
the tail, so Felix refuses it and the tracker rebuilds.

The tracker does not defend against Felix losing a write it acknowledged. A
record Felix never acknowledged can still be cut, such as a publish whose
reply was lost; the tracker treats that as a lost reply and reads the log again.

#### Snapshots on disk

Set `KBL_TRACKER_SNAPSHOT_DIR` (or `--snapshot-dir`) and the tracker keeps
snapshots in `<dir>/<team>/snapshot-<records>.json`, so a restart folds only the
records since the newest one. The tracker still reads all of `work.events` and
hashes it, so the saving is the fold, not the read. A file holds the state, the
per-record data the tracker keeps beside it (claims, request keys, which edges
ingest made) and the chain links before it, with a digest of the body on its
first line. Message texts are not in it; a read of one that is not in memory
fetches it from the log, as after an eviction.

Every rebuild of the state tries the files newest first: the boot, and each
rebuild after the writer lease is retaken or goes stale. It uses the first that
passes the digest, the fold revision and the hash chain over the log, and logs
and skips each one that does not: damaged, cut short, from another revision, or
ahead of a log that lost its tail. A skipped file stays, so a log that was only
briefly short uses it again once it is back. A file the log contradicts
is removed once a rebuild has the log: each file carries the chain at every
earlier save, and one whose chain differs from the log at a point the log
covers was made from a log that was trimmed or started over, whatever its
record count. A file ahead of the log is kept, since the log may only be
short. Saving then keeps the last three of
what is left, and never removes the file it just wrote. With none usable it folds from the start. The folder is derived
data, so deleting it only costs a slower rebuild. A team folder that is a
symlink is not used. The disk work runs off the async workers.

`KBL_TRACKER_SNAPSHOT_EVERY` (2,000 records by default, `--snapshot-every`) sets
how often a snapshot is written, and 0 turns saving off. Smaller means a restart
folds less and the disk is written more; each save copies the whole state and
writes it, so it should stay well above the records a busy minute adds. A save
is temp file, `fsync`, rename, `fsync` of the folder, so a crash leaves the old
file. The last three are kept (the one just written always among them), and the
folder is mode 700. A failed write is logged and the tracker carries on.

Two things write snapshots. A rebuild (boot, lease retake, stale recovery)
writes one when it folded `every` records past the newest. The running tracker
writes one each time `every` records have landed since the last save, so a
tracker that never restarts keeps its snapshots current. Each landed record is
applied under the core lock and then, if a save is due, the state and the
per-record data are copied at that record, which is the one point where they
equal the fold of the log to its offset. The hashing and the file write run on
a blocking thread, so an append waits only for the copy, once per `every`
records. The hash chain is extended from the last save: the tracker keeps the
chain's head and the records since, not the log, so a save hashes only those
records. One save runs at a time per state, so one copy exists beside the live one (a
rebuild can briefly overlap the last save of the state it replaced). Each
rebuild starts a new generation for the folder, and a save taken before it
writes and prunes nothing, so it cannot remove a file the rebuild restored from. Records that land during a save wait for the next; if a stuck
disk lets more than the larger of 4 x `every` and 10,000 pile up, the tracker
logs it and stops saving until its next rebuild, which restarts from the log.
A snapshot is never trusted on how it was made: the next rebuild checks every
file against the log, and a file that does not match is skipped, so a
stale or foreign file costs a full fold. The check covers the records, not the
state inside the file, which is why the copy is taken at a record boundary. Run the tracker on a disk that survives
restarts, or the folder is empty each time.

Each record carries a format. A tracker that finds a record of a newer format
than it reads does not serve, instead of skipping the record.
[upgrades.md](upgrades.md) has the upgrade order, how to go back, and the
rules for changing a record.

Felix cannot yet tell the tracker which principal a token belongs to, so the
tracker reads a token map from a JSON file (`--tokens-file`, or
`KBL_TRACKER_TOKENS_FILE`). The file must be mode 600 or 400, a token may be listed
once only, and tokens are compared in constant time:

```json
{
  "agents": { "<token>": "w1" }, "people": { "<token>": "gabriel" }, "ingest": { "<token>": "ingest-gh" },
  "ingest_sources": { "ingest-gh": "github" },
  "grants": { "w1": ["github:GetFelix/felix-gateway"] }
}
```

`ingest_sources` is optional. It ties an ingest worker (by the name its token
maps to) to one source, `github` or `jira`. A tied worker imports and writes
only for that source's roots, with one exception: the `github` worker may
record the state of a pull request on a root from any source, since agents
open their requests on GitHub whatever tracker the issue is in. A worker with
no entry is not tied and reaches every root, which is only appropriate when
one worker runs, so the tracker refuses to start when some workers are tied
and another is not. A tied worker other than `github` lists only its own
source's roots. Tie each worker when a Jira worker and a GitHub worker run
together. The tracker refuses a key it does not know in this file, so a
misspelling fails at startup. A tracker from before `ingest_sources` ignores
it, so downgrading removes the ties.

`emails` is optional. It maps a person to the email their identity provider
vouches for, `{ "gabriel": "gabriel@example.com" }`, compared without case.
With a sign-in file (`--sign-in-file`, or `KBL_SIGN_IN_FILE`), people sign in
to the dashboard through Entra ID, Keycloak, another OIDC provider or GitHub,
and the tracker matches the verified email to this map. Nobody else gets in,
and nobody is created. The tracker then accepts its own short-lived signed
tokens wherever it accepts a person token, for the teams whose file names
that person; taking a person out of the map or the file ends their sign-in
at its next use. The routes, the sign-in file and each provider's set-up are
in [sign-in](design/sign-in.md). Person tokens keep working for scripts.

With a save file (`--save-file`, or `KBL_SAVE_FILE`), a triager or above can save an artifact they edited as a pull
request, as themselves (see [the spec editor](design/spec-editor.md#saving-as-a-pull-request)). The file is JSON:

```json
{
  "client_id": "Iv23li...",
  "client_secret_file": "github-app-client-secret",
  "public_url": "https://kbl.example.com",
  "dashboard_url": "https://kbl.example.com"
}
```

`client_id` and the secret are the GitHub App's own (the App ingest signs in as), and the secret file must be mode 600
or 400. Register `<public_url>/v1/docs/save/callback` as the App's callback URL, and give the App Contents and Pull
requests write. Ingest's own tokens are still narrowed to what it uses, so the raised permission is only in a person's
token, which the tracker holds in memory for one save and never stores. `dashboard_url` defaults to `public_url`.
`web_url` and `api_url` default to `https://github.com` and `https://api.github.com`, for GitHub Enterprise; plain
`http` needs `allow_insecure_http`. Without the file, Save stays disabled with its reason.

`grants` is optional. It lists, per agent, the repositories it may file a
[prerequisite](#prerequisites-in-another-repo) in or link to, beyond the
repository of the tree it is working in. Each entry is `source:owner/repo`, so a
grant for `github:GetFelix/felix-gateway` does not reach a repository with the
same name in another source. The source is the name ingest records, such as
`github`, and is compared exactly. An agent with no grant can reach only its own
tree's repository.

The tracker listens on `127.0.0.1:8790` (`--listen`, or `KBL_TRACKER_LISTEN`)
and serves plain HTTP, so every bearer token crosses the socket in the clear.
It refuses to start on an address other than loopback unless you say a proxy
in front of it terminates TLS, with `--behind-tls-proxy` (or
`KBL_TRACKER_BEHIND_TLS_PROXY=true`). A proxy on the same host that forwards
to `127.0.0.1:8790` needs no flag; the flag is only for a tracker that must
listen on another address. Agents and ingest then call the proxy's `https://`
address. The callers do not check this: a `KBL_TRACKER_URL` or ingest
`tracker.url` that starts with `http://` and names another host sends the
token in the clear.

An agent's token maps to its name, which goes on every record it causes and is
the consumer-group member name. `kbl-mcp` reads `KBL_TRACKER_URL` and
`KBL_TRACKER_TOKEN`; without them the work tools say they are not set up.
Each session needs a token of its own; `kbl-tool agent add` makes one
([One agent token per session](#one-agent-token-per-session)).

| Call | Token | Does |
|---|---|---|
| `POST /v1/work/next` `{wait_seconds}` | agent | Polls `p0` to `p3` as the agent, writes `claimed`, answers with the item, its `attempt` and the `claimed` record's `offset`. An agent that already holds one gets it again, marked `resumed` For an item under a feature the reply also has `feature` (`{id, spec, version, rulings}`, every current ruling with its text) and `rulings_version`, the version the `claimed` record kept. A body may carry `procedures`, a map from kind to `{name, revision}`: the work procedure the client attaches for each kind. It narrows nothing; on a log at [format 33](upgrades.md#formats) the `claimed` record keeps the one for the item's kind as `procedure`. `kbl-mcp` sends its own and puts the procedure's text on each claim reply as `procedure` (`{name, revision, text}`), fresh or resumed, and `kbl-worker` and `kbl-escalate` as `skills` on its first claim. |
| `POST /v1/work/extend` `{item, usage?}` | agent | Extends the delivery. `usage` is what each model used since the claim or its last ask, the whole so far; from format 41 a rise is logged as `usage_reported` and charged, and once the root's cost budget is spent the extension answers `409` with `why: over_budget` and the claim ends (see [Usage as the claim goes](#usage-as-the-claim-goes)). Usage the fold refuses is answered as `usage_refused` and the extension stands. `409` with `why: lost` means the claim lapsed; `503` means the tracker could not confirm its lease, so call again. After a `stale_claim` that check renews the lease, possibly twice and behind a renewal already running, each lease call giving up after 3 seconds, so with a slow Felix the `503` can take tens of seconds For an item under a feature the reply also has `rulings_version` (the set now), `built_on` (the version the item is built on) and `rulings_moved: true` when they differ. |
| `POST /v1/work/complete` `{item, claim?, attempt?, usage, runs?}` | agent | Writes `done`, then acks. `runs` is `[{url, wants?}]`, see [Waiting on workflow runs](#waiting-on-workflow-runs); a run that is not one of the item's repo is refused as `bad_run`. Answers with the record's `offset`. A retry that lands while the tracker rebuilds after a lost reply gets `503`, so call again. A `fix` held by a worker bound to a project completes only once a pull request in that project is recorded on the item or an ancestor (with `work_progress`); otherwise it is refused as `no_evidence`, and the first refusal of the attempt is logged as `refused` with `op: complete`. Triage, augment and other kinds need none. When no change is needed, the worker asks with `work_ask` and a person closes the item with the reason |
| `POST /v1/work/release` `{item, claim?, attempt?, reason, usage}` | agent | Writes `released`, then hands the delivery back. Answers with the record's `offset` |
| `POST /v1/work/give_up` `{item, claim?, attempt?, reason, usage}` | agent | Writes `gave_up`, then hands the delivery back, or acks it when the item is out of tries. Answers with the record's `offset` |
| `POST /v1/work/records` `{record}` | person | Appends a record a person may write, if the fold accepts it |
| `POST /v1/work/claims/pause` `{paused, reason?}` | person | Pauses new claims before an upgrade (`paused: true`), or takes them again. While paused, `work_next` answers `claimed: false` with `paused` and the reason, and `work_peek` lists nothing; an agent still gets back the item it holds. Answers `{paused, held, held_items}`, so an upgrade can wait for `held` to reach 0. Kept in memory: a restarted tracker takes claims again |
| `POST /v1/ingest/records` `{record}` | ingest | Appends an upstream sync record (`imported`, `accepted`, `context`, `linked`, `unlinked` of an edge ingest made, `updated`, `left_scope`, `returned_to_scope`, `reopened`, a `triage` or `augment` `proposed`, a `closed` as completed or upstream, and for a feature an upstream `ruling_proposed`, a `spec_fetched`, a `proposal_source_changed`, a `doc_read`, a `doc_pr_read`, a `code_index_read` and a `code_analysis_read`, and the outcome of a ruling's comment as `writeback_posted` or `writeback_failed`, never a ruling, an accept, a reject or a publish) as the tracker's role under ingest's name, if the fold accepts it. A `context` with the same text as the entry already holds, on an entry no agent wrote, logs nothing and answers `unchanged: true` with the entry's offset, so an ingest that lost its saved state and writes every open root's entries again does not grow the log |
| `GET /v1/ingest/roots` | ingest | Every imported root: item, source, upstream id, stage, whether it is closed, whether upstream sync (not a person) closed it (and whether that close was a merge) or last reopened it, whether upstream sync took it out of scope (`left_scope_by_sync`), whether it has children, whether an agent holds it, its pull request, when it was first claimed, its pull request status, and whether its current open request has a merge recommendation, green checks, no open review fixes, and green check evidence on the reviewed head that passes every rules check mapped to CI (`merge_ready`) |
| `GET /v1/ingest/features` | ingest | The open [features](design/feature-spaces.md#upstream) of the worker's source (every source for a token tied to none): item, repo, upstream issue, the spec link, the published commits that still have no stored copy (at most 3, newest first) and the proposals already made from upstream comments with the digest of each comment as first read, and the committed rulings whose comment on the issue is still queued (at most 5, with the committed title and text, the committer and the ruling it supersedes), and `code`: per repo the feature's code is in, its code links with the links version, the call graph in force, the last failed read and whether the analysis in force is current. A feature whose repo, or whose spec's repo, the team closed is left out, and so is a closed feature. At most 100 |
| `POST /v1/ingest/specs` `{text}` | ingest | Stores a spec copy, at most 256 KiB, under the hash of its bytes and answers `{digest}`. The same bytes store once. It stores only while an open feature has a published commit still waiting for a copy; otherwise it answers `not_wanted`. A `spec_fetched` record may name only a digest stored here |
| `POST /v1/ingest/callgraphs?repo=&commit=` with the file as the body | ingest | Checks a [call-graph file](design/spec-editor.md#call-graph) again with the core's `callgraph::parse` (at most 16 MiB, `413` past it; a refusal names the code, such as `bad_syntax` or `wrong_commit`), stores it in the team cache under the hash of its bytes, and answers `{digest, symbols, edges}`. Only for a repo an open feature of the worker's source names as its own or links code in (`not_wanted`). A `code_index_read` must name a file stored here with its commit and counts (`no_such_index`) |
| `POST /v1/ingest/slices` with the slice as the body | ingest | Stores the slice of a call graph an analysis names, at most 1 MiB, checked by `callgraph::parse_slice` (`bad_slice`), for a feature of the worker's source and a stored index (`no_such_index`), and answers `{digest}`. A `code_analysis_read` must name a slice stored here whose feature, repo, index and call paths are its own (`no_such_slice`, `slice_mismatch`) |
| `GET`, `PUT /v1/ingest/state/{source}` | ingest | Ingest's saved state (cursor and bookkeeping) of one source, such as `github:o/r`, kept in the `work.tracker` cache. A `PUT` names the version it read and is refused with `stale_state` if another save came first, and with `stale_lease` if the source is leased and the caller does not hold its current epoch |
| `DELETE /v1/ingest/state/{adapter}` | ingest | Removes the one blob an older ingest kept, once it is split by source |
| `PUT /v1/ingest/status/{source}` | ingest | How the last poll of a source went, kept at `ingest/status/{source}` with the size of its state |
| `GET`, `PUT /v1/ingest/backoff/{pool}` | ingest | A budget pool's shared backoff, kept in the org's cache. `PUT {"wait_s": 120}` holds every worker of the pool off for that long (the later time wins, at most an hour); both answer `{"remaining_ms"}`. Refused with 403 unless one of the caller's team's connections spends the pool |
| `GET /v1/me` | person | The person's teams and role in each. A person in the token file is an org admin: `{"person": "gabriel", "org_admin": true, "current_format": 24, "teams": [{"team": "default", "role": "admin", "review_limit": 3, "log_format": 24}]}`. `log_format` is the format the team's log is at, null while the team is not serving; `current_format` is the highest this build writes ([formats](upgrades.md#formats)). `role` is the person's role in the team (`admin` for an org admin), `repos` is there when it is narrowed, and a team where they have no role is left out |

A call that ends a claim (`complete`, `release`, `give_up`, and a
`prerequisite` post that ends it) can be retried safely when its answer was
lost, for example because the tracker died after writing the record. Send
`claim`, the `offset` from the claim's answer, as `kbl-mcp` does (it also
sends `attempt`). If that claim already ended with the same kind of record,
written by this agent (for a prerequisite, naming the same item), the tracker
writes nothing and answers as the first call did, with `replayed: true` and
the record's `offset`. A `claim` that is not the one the agent holds never
ends the claim it holds now, so a retry after the agent claimed the same item
again cannot end the new claim. Anything else is `lost` (or not held) and
writes nothing: a claim the tracker released as `lapsed`, another agent's
claim, or another kind of record.

Without `claim`, `attempt` does the same for the agent's latest claim of that
attempt. An attempt number is shared by every claim of a retried attempt, so
it cannot tell an old claim from a new one of the same attempt. Without
either, as from an older `kbl-mcp`, a retry is never replayed.

#### Request keys

Every other write an agent or a person makes can carry an optional
`request_key` (1 to 64 characters of letters, digits, `-` and `_`). If a call
may have landed and its answer was lost, send it again with the same key and
the same body: the tracker writes nothing and answers with the first write,
`{"item", "kind", "offset", "replayed": true}`. The reply names the first
record; it is not a copy of the first answer, which may have carried more.
Agent routes: `post` (not a `prerequisite`, which is retried by its claim and
refuses a `request_key`), `link`, `context/add`, `progress`, `decide`,
`finding`, `verdict`, `triage`, `step`, `edit`, `ask`, `answer`, `rulings`, `rulings/propose`, `rulings/finding` and `docs/propose`. Person routes:
`records`, `proposals/accept`, `proposals/edit`, `proposals/reject`,
`proposals/undo-admission`, `questions/answer`, `note`, `tier`, `close`, `unlink`, `budget`, `prices`,
`rules`, `flag`, `unflag`, and every `features` write. The `kbl-mcp` tools for these take `request_key` too.

- **Where it is kept.** On the record the call wrote, as `req` beside `at_ms`
  and `by`, with a digest of the route and the body. A restarted tracker, or
  one that takes over, folds the log and finds the keys again. A reader that
  predates the field ignores it and folds as before, so replay of old logs does
  not change.
- **Upgrades.** `req` is a new optional field on the record. A reader that
  predates it ignores the field. During a rolling upgrade or downgrade, a
  tracker that predates request keys can hold the writer lease: it neither
  reads nor honors keys, so a keyed call it serves is written again on retry.
  Keep retrying under a key only once every tracker runs this version.
- **A caller that hangs up.** A write whose caller goes away while it is in
  flight may have landed. The tracker marks its state stale, so the next call
  rebuilds from the log, finds the key, and replays it.
- **Whose.** Each caller (an agent, or a person) has its own keys. Another
  caller's key is not a hit, and a person's key is not an agent's.
- **How long.** The last 256 keyed writes of each caller. A key older than that
  is forgotten and a call that reuses it writes again, so use a fresh key per
  call and keep retrying only while the answer is still in doubt.
- **A different body.** The same key with another body, or on another route, is
  `409` with `why: request_key_reused` and writes nothing.
- **Two at once.** A call whose key is still being written answers `503`; send
  it again and it gets the first write.
- **Refusals are not remembered.** Only a write that lands remembers its key, so
  a call the fold refused can be corrected and sent again under the same key.
- **The writer fence.** A replay writes nothing, so it takes no part in the
  `publish_if` fence. A write that does happen is as fenced as any other: if
  another tracker took over, the conditional write is refused, and the retry
  rebuilds from the log, finds the key if the other tracker wrote it, and
  answers with that record.
- **Not covered.** `work_next`, `extend` and the calls that end a claim (see
  above). The ingest routes need no key: they are idempotent by upstream id.

Every work and ingest route is also served under `/v1/teams/{team}/`, for
example `/v1/teams/default/work/next`. See [Which team a call is for](#teams).
A team takes at most `KBL_TEAM_INFLIGHT` calls at once (64 by default). A call
over that answers `503` with `why: team_busy` and `Retry-After: 1`. Waiting
`work_next` calls have a pool of the same size of their own, so agents waiting
for work never hold up a holder's `extend` or `complete`.

The other work tools are one route each, all with an agent's token. Every one
writes a single record attributed to that agent and answers with the record's
`offset`, which `decide` and `record_step` hand back so a later `edit` or
citation can name them. A refusal is a `409` with a `why` (`not_held`,
`over_budget`, `limit_reached`, `cycle`, `missing_field` and so on); a body that
does not parse, an unknown kind of work or text over the inline limit is a
`400` or `422` and tries nothing.

| Call | Does |
|---|---|
| `POST /v1/work/post` `{item, key, work, title}` | `work` is `split`, `augment`, `question` or `test` for a child under the held `item`, or `proposal` for out-of-scope work. The item's id comes from the key, so the same key again answers with the first item (`created: false`) and writes nothing. That answer carries `stage` and `closure` (null while open), so a key that hit a closed or rejected item (`stage: closed`, `closure: rejected`) is not mistaken for live work; the call does not reopen it, so use a new key |
| `POST /v1/work/post` `{item, key, work: "prerequisite", ...}` | Work another repo must do first. From a held triage item it is for the item under triage. See [Prerequisites in another repo](#prerequisites-in-another-repo) |
| `POST /v1/work/link` `{item, to}` | `item` waits on `to`. The agent must hold `item`, a child of it, or its parent, and both must be in one tree. The edge is refused with `cycle` if `to` already waits on `item`, directly or through other items |
| `POST /v1/work/rules/read` `{item}` | Reads the rules in effect for the held item |
| `POST /v1/work/scenarios/read` `{item}` | Agent only, for the holder of a verify review who never worked on its root. Answers `{item, root, pr, head, version, scenarios}`, each scenario with its name, text and any result. `409` with `why: not_verify` for any other item, `scenarios_changed` once a person has set new ones, `403` for an author of the tree. See [Holdout scenarios](#holdout-scenarios) |
| `POST /v1/work/scenarios/result` `{item, head, scenario, result, note?, url?}` | Agent only, for the holder of a verify review. Writes `scenario_result`: `passed`, `failed` or `unknown` for one scenario on the item's head. `409` with `stale_head`, `bad_scenario` or `duplicate` writes nothing. Format 37 |
| `POST /v1/work/retro/propose` `{item, change, why, signals}` | Agent only, for the holder of a `retro` item. Writes `retro_proposed`: `change` is `{kind: "rules", text}`, `{kind: "check", command, ci?}` or `{kind: "procedure", procedure, text}`, `signals` the offsets of the item's signals it rests on. `409` with `why: not_retro` for any other item, `duplicate` for a second proposal or a check the repo already runs, `bad_retro` for a signal the item does not list. Format 40. See [Retro](#retro) |
| `POST /v1/work/rulings` `{item, ack?}` | Agent only. Reads the ruling set of the feature the held item is under, as `{item, feature, built_on}`. With `ack` it writes `rulings_seen` for the version it read and answers `seen: {version, offset}`. `409` with `why: not_under_a_feature` for an item under no feature |
| `POST /v1/work/rulings/propose` `{item, title, text}` | Agent only. Writes `ruling_proposed` on the feature the held item is under, as the token's agent, and answers `{proposal, feature, offset}`. `409` with `why: not_under_a_feature`, `feature_closed` or `limit_reached` (3 open from this agent, 30 open from agents, 20 ever from this agent, or 500 proposals on the feature). A person's token is refused |
| `POST /v1/work/rulings/finding` `{item, text}` | Agent only. Writes a `finding` thread entry, never a reply, and answers `{n, feature, offset}`. At most 5 an attempt and 100 on a feature (`limit_reached`) |
| `POST /v1/work/docs` `{item}` | Agent only, for the holder of an `analysis` item. Reads the feature's docs, rels, items, edges, link proposals and `code_index`, as `work_docs` says. `409` with `why: not_analysis` for any other item |
| `POST /v1/work/docs/propose` `{item, link, reason, docs?}` | Agent only, for the holder of an `analysis` item. Writes `analysis_proposed` on the feature above it, as the token's agent, and answers `{proposal, feature, offset}`. The link is checked by the rules of the record an accept would write, so `409` with `cycle`, `outside_feature`, `unknown_doc`, `duplicate`, `no_change` or `bad_path` writes nothing; `unknown_repo` for a proposed doc in a repo the team's work does not name; `limit_reached` past 40 open from this agent, 100 open from agents, 200 ever from this agent or 1000 on the feature |
| `POST /v1/work/context` `{item}` | Reads an item's context entries and the notes people left for the attempt, and the [architecture slice](#the-architecture-slice) when its repo has a map. Under a feature whose ruling set moved past the version the item is built on, it also has `rulings_moved`, `rulings_version` and `built_on` |
| `POST /v1/work/context/add` `{item, entry, text}` | Writes a context entry on an item the agent holds, or on the parent of a child it holds. An agent replaces only entries it wrote itself: upstream text, the fold's entries and a person's notes stay as written |
| `POST /v1/work/progress` `{item, note, branch, pr}` | Records progress on the held item. Like every write about the held item, its answer says `rulings_moved`, with `rulings_version` and `built_on`, when the feature's ruling set moved past the version the item is built on |
| `POST /v1/work/decide` | A decision: `phase`, `so_far`, `why` and `commit` are required; `evidence` is a list of `{stream, offset}` (see Evidence below) |
| `POST /v1/work/step` `{item, command, exit_code, output}` | A command the agent ran |
| `POST /v1/work/edit` `{item, file, hunk, decision}` | A code change and the offset of the decision it carries out |
| `POST /v1/work/ask` `{item, text, options?, default?}` / `POST /v1/work/answer` `{item, question, text?, chosen?, evidence}` | Asks a person, or answers as the holder of a `question` item. Below format 14 an answer starts resume work; see [Questions with choices](#questions-with-choices). From 14 the ask ends the claim and answers `claim: ended`; see [Questions and waits free the agent](#questions-and-waits-free-the-agent) |

**Evidence.** A decision, an answer and a new prerequisite can cite evidence: records that
show why, as `{stream, offset}`. A person reads them as support, so the
tracker holds them to the item's own tree. Each one must be a `work.events`
record that names an item with the same root, written before the record that
cites it. When another tree's record created the root, such as a deferred
finding or a prerequisite proposal, the tree may also cite that record, which
the root's context entry points at. A proposal is its own root, so the item
that filed it cannot cite records of the proposal's tree. Anything else is
refused: another tree's record answers `evidence_outside_tree`, another stream
`evidence_stream`, a later offset
`evidence_from_the_future`. A writer who may not make the record gets the
fold's refusal instead, so it learns nothing about where a record is. The
check runs before the append, so logs written before it fold as they did.

A redo (`forked_from`) of an item whose pull request has a failed check must
name a note: a `human_input` on the item, written after the `pr_status` that
reported the failure. Without one, or with an older note, the tracker answers
`note_required`. The note is what the next attempt starts from, and it shows
that someone read the failure before running the work again. A new pull
request on the item starts a new failure, and green checks end it. This check
also runs before the append, so it only sees a failure already reported: a
redo made while the checks are still running needs no note.

What happens to the redo next depends on the log's format
([upgrades](upgrades.md#formats)). Below format 4 the failed check keeps the
item in Needs you, so the redo waits until the checks are green. From format
4 the redo is handed out while the check is still red, as long as the item
has a note newer than the failure. If its claim is released or lapses, the
same attempt is handed out again until it is done. Each failure needs its own
read: if the checks fail again, for example after a re-run or after the redo
pushed, the item goes back to Needs you until a person writes a note on it
(any note on the item counts). That note is the way out; no new redo is
needed. Until then, or if no note is written, the redo waits for green.

Text in a record stays inline up to 4 KiB. Longer text is an artifact the
caller stored first and names by its hash; `kbl-mcp` does that for the
agent, and the tracker refuses long inline text.

**Secrets are cut out.** Tool output and diffs can carry a token the agent
read from its environment. Before any record an agent writes reaches the log,
the tracker replaces anything in its free text shaped like a known secret with
`[redacted]`: GitHub, GitLab, Slack, Google, npm and Stripe tokens, model
provider keys, AWS access key IDs, JWTs, `Bearer` and `Basic` credentials,
`token=` and `access_token=` values, the user and password in a URL, and a PEM
private key block. A person's note gets the same treatment, since people paste
tokens too. `kbl-mcp` does the same before it stores long text as an artifact,
a task's result, or a task's title or release reason. A secret with no
recognisable shape is not caught: an AWS secret access key is 40 characters
with no prefix, and so are many passwords. The match can also cut a name that
looks enough like a token, such as a branch `xoxb-2-RotateTokensV2x`. An
agent's grants should not include secrets it does not need.

The dashboard's actions are routes with a person's token. Each appends one
record if the fold accepts it:

| Call | Records |
|---|---|
| `POST /v1/work/proposals/accept` `{item, tier?}` | `accepted`. A proposal's tier comes from the edit, then this call, then triage |
| `POST /v1/work/proposals/edit` `{item, title?, tier?, depends_on?, split?, proposal?}` | `edited`, for an item nobody has accepted yet. `depends_on` and `split` replace the lists in triage's answer for the item and need `proposal`, the offset of the answer the person read (`proposal.at` in the item's row); see [Adjusting triage's advice](#adjusting-triages-advice). Needs format 17 |
| `POST /v1/work/proposals/reject` `{item}` | `rejected`, for an item nobody has accepted |
| `POST /v1/work/proposals/undo-admission` `{item}` | `admission_undone`, for a root the [triage policy](#accepting-routine-triage-by-policy) accepted and no agent has held. It goes back to Triage and the policy leaves it alone. Needs format 25 |
| `POST /v1/work/questions/answer` `{item, text?, chosen?, moves_to?, question?, evidence?}` | `answer`. The question defaults to the open one. `moves_to` is `{source, repo, title}` |
| `POST /v1/work/tier` `{item, tier}` | `tier_changed`. A ready item is published again on its new tier |
| `POST /v1/work/note` `{item, text, attempt?, input?}` (`text` is `{"text": ...}`) | `human_input`: a note, a review comment, an answer or a priority change, with the person who wrote it. `input` is `note` (the default), `review_comment`, `answer` or `priority_change`; it only labels the note, and a tier changes through `/v1/work/tier`. `attempt` ties it to one attempt; without it the note is on the item. A redo names one of these as its note. Known secret shapes in `text` are replaced with `[redacted]` |
| `POST /v1/work/close` `{item, why?}` | `closed`, with `merged`, `completed`, `dismissed` or `upstream` (default `dismissed`). Open descendants are cancelled |
| `POST /v1/work/unlink` `{item, to}` | `unlinked` |
| `POST /v1/work/relate` `{item, to}` / `POST /v1/work/unrelate` `{item, to}` | `related` / `unrelated`: a soft link between two items that holds neither back, shown on both. [Format 18](upgrades.md#formats); below it, refused with `format`. See [Related items](#related-items) |
| `POST /v1/work/budget` `{root, items_left, max_depth, cost_left_micros, redos_per_item, asks?}` | `budget_set` (not for a feature root, which `features/budget` raises), the only way a budget goes up |
| `POST /v1/work/workers` `{worker, vendor?, profile?, model?, project?, environment?}` (agent token) | `worker_started`. Registers a worker named `<your name>-<suffix>` that acts for you, and returns its token once. With `project` (`{source, repo}`, [format 32](upgrades.md#formats)) the worker takes work only in that project: every `work_next` and `work_peek` it makes is held to it whatever filter it sends, a `repo` for another project is refused as `outside_project`, and `work_progress` refuses a `pr` in another repo (`pr_outside_project`). Capped by `KBL_MAX_WORKERS` per supervisor (default 8) and `KBL_MAX_TEAM_WORKERS` per team (default 32), refused with `worker_cap` past them. `environment` (`{kind: "container", image, network}`, [format 39](upgrades.md#formats)) records that the supervisor runs the worker in a container: an image pinned by digest and a network that is `none` or a plain name other than `host`; anything else is refused before a write. [Format 21](upgrades.md#formats); see [supervise](design/supervise.md#environments-format-39-built) |
| `POST /v1/work/workers/stop` `{worker}` (agent or person token) | `worker_stopped`. The worker's token stops working and the item it holds goes back in the same call, at no cost to its tries (a stop whose release did not land is finished by the next sweep). The dashboard's Workers dialog sends it with the viewer's person token. When a supervisor is revoked, removed or given another token, the tracker stops its workers and releases their holds at no cost to the items' tries |
| `POST /v1/work/workers/finish` `{}` (a worker's token) | `worker_finished`. The worker says it is done: it ends like a stop, and anything it holds goes back and spends a try. Refused for any other token. [Format 24](upgrades.md#formats); see [supervise](design/supervise.md#hook-workers-that-finish) |
| `POST /v1/work/workers/alive` `{workers}` (a supervisor's token) | `worker_alive`. The supervisor says which of its live workers' processes are running; names that are not its live workers are left out, and nothing is written when none is left. Refused for a worker's or a person's token. [Format 26](upgrades.md#formats); see [supervise](design/supervise.md#heartbeat) |
| `POST /v1/work/workers/exchange` `{code}` (no token) | Trades the one-time code a start with `exchange: true` answered, instead of a token, for the worker's token. A code works once and for 10 minutes and is kept in memory only, so a tracker restart loses it. For hosted workers started through a hook; see [supervise](design/supervise.md) |
| `GET /v1/work/workers` (agent or person token) | Your workers, or every worker for a person: supervisor, vendor, profile, model, environment (format 39, null for a host worker), what each holds, when it stopped, and whether it finished on its own |
| `POST /v1/work/prices` `{model, unit, price_micros, effective_from_ms?, expected_price?}` | `price_set`: the price of one unit of a model from now, or from a later time. See [Cost and spend](#cost-and-spend) |
| `POST /v1/work/rules` `{source, repo, root?, text?, checks?, ci?}` (`text` is a string, `ci` maps a check to its CI check) | `rules_set`, the [standing rules](#standing-rules) for a repo or one root |
| `POST /v1/work/scenarios` `{item, scenarios}` (person token) | `scenarios_set`: the [holdout scenarios](#holdout-scenarios) of a root or a feature, each `{name, text}`. An empty list removes them. On a feature only its deciders may set them. Format 37 |
| `POST /v1/work/review-checks` `{source, repo, checks}` (person token) | `review_checks_set`: a repo's [review checks](#review-checks), each `{name, paths, tier?, text}`. A tier must be one of `KBL_REVIEW_TIERS`. An empty list removes them. Format 47 |
| `POST /v1/work/contenders` `{item, n, tier?}` (person token) | `contenders_set`: have a fix root tried by `n` [contenders](#best-of-n), 2 to 4, and picked by a select review for `tier`, the final review's when left out. Format 51 |
| `POST /v1/work/lanes` `{source, repo, rules, default?}` (person token) | `lanes_set`: the [risk lanes](#risk-lanes) of a repo, each rule `{paths?, labels?, lane}`, and the lane of an unmatched path. An empty list removes them. Shadow only. Format 38 |
| `POST /v1/work/retro` `{source, repo, threshold?, off?}` (person token) | `retro_set`: the signals a repo collects before a [retro](#retro) opens, 1 to 50, the default 5 when left out, or `off: true` to open none. Format 40 |
| `POST /v1/work/retro/accept` `{item}` (person token) | `retro_accepted`: accepts the proposal of a finished retro. A rules or check proposal becomes the repo's rules at this record; a procedure edit is recorded. `409` with `not_ready` while an agent holds it, `stale_proposal` when the repo's rules text moved since the proposal. Format 40 |
| `POST /v1/work/retro/reject` `{item, reason?}` (person token) | `retro_rejected`: turns a retro's proposal down and closes the retro. Format 40 |
| `POST /v1/work/architecture` `{source, repo}` (person token) | `architecture_requested` with reason `asked`: opens a review of the repo's [architecture files](#architecture-station) unless one is open (`duplicate`). Format 54 |
| `POST /v1/work/architecture/settings` `{source, repo, every_days?, off?}` (person token) | `architecture_set`: days between the station's sweeps of the repo, 1 to 90, the default 7 when left out, or `off: true` to stop ingest's drafts and sweeps. Format 54 |
| `POST /v1/work/architecture/backfill` `{source, repo, commits: [{commit, committed_ms, files}]}` (person token) | `architecture_changed` with `backfill`, one for each commit whose architecture tree differs from the last, oldest first, before the repo's first live change (`history_started`). At most 50 commits and 8 MiB of text. See [backfill from git](#backfill-from-git). Format 59 |
| `POST /v1/work/auto-merge` `{source, repo, on}` (person token) | `auto_merge_set`: turns [auto-merge](#auto-merge) on for a repo whose lane gate is open (`gate_closed` otherwise), or off. Format 57 |
| `POST /v1/work/structure` `{item, edges: [{from, to}], why}` (person token) | `structure_approved`: covers links between components a root's request adds, so it may be merge-ready ([structural changes](#structural-changes)). Format 61 |
| `POST /v1/work/incidents/settings` `{source, repo, window_hours}` (person token) | `incident_settings_set`: the hours before an [incident](#incidents) in which a deploy makes a merged root of the repo a suspect, 1 to 720 (default 72). Format 60 |
| `POST /v1/work/line/stop` `{source, repo, reason, fix?}` (person token) | `line_stopped`: [stops the repo's line](#stopping-the-line), so claims of work that would push to it wait. `fix` names an open item that fixes the cause, which stays claimable. Format 56 |
| `POST /v1/work/line/restart` `{source, repo, why}` (person token) | `line_restarted`: restarts the repo's line. Format 56 |
| `POST /v1/work/line/settings` `{source, repo, on_main_red}` (person token) | `line_set`: whether a red default branch stops the repo's line. Off by default. Format 56 |
| `POST /v1/work/flag` `{item}` | `flagged` with `flagged: true`: the item moves to Needs you and is not handed out. See [Flagging an item for a person](#flagging-an-item-for-a-person) |
| `POST /v1/work/unflag` `{item}` | `flagged` with `flagged: false`: the item leaves Needs you, unless it waits there for another reason |
| `POST /v1/work/retry` `{item}` | `retried`: an item that used its tries gets a fresh set. See [Card actions on My queue](#card-actions-on-my-queue) |
| `POST /v1/work/redo` `{item, from_attempt, at, note?}` | `forked_from`: a new attempt branches from the decision at offset `at` on `from_attempt`. `note` is the offset of a `human_input` from `/v1/work/note` that steers it. The fold refuses a closed item, one an agent holds, one with a redo already waiting, an unknown attempt or decision, two open attempts, and a spent `redos_per_item`; a red check on the open pull request needs a note written since (`note_required`). See [Redo from here](decision-replay.md#redo-from-here) |
| `POST /v1/work/snooze` `{item, until_ms}` | `snoozed`: My queue hides the item until `until_ms` |
| `POST /v1/work/block` `{item, reason, until_ms?, resource?}` | `block_set`: no agent is handed the item until `until_ms` or until a person lifts it. Needs `until_ms`, `resource` or both. See [Blocking an item](#blocking-an-item) |
| `POST /v1/work/lift-block` `{item}` | `block_cleared`: the item can be handed out again |
| `POST /v1/work/lift-resource` `{resource}` | `resource_lifted`: every item whose block still holds and names `resource` can be handed out again, in one record. See [Blocking an item](#blocking-an-item) |
| `POST /v1/work/park` `{item}` | `parked` with `parked: true`: My queue hides the item until it waits for a new reason |
| `POST /v1/work/unpark` `{item}` | `parked` with `parked: false`: the item is in My queue again |
| `POST /v1/work/unblock` `{item, to}` | `unblocked`: marks the dependency `to` resolved, so the item no longer waits on it |
| `POST /v1/work/request-review` `{item, reviewer}` | `review_requested`: records that the item's open pull request was put to `reviewer`. See [Review actions and summary marks](#review-actions-and-summary-marks) |
| `POST /v1/work/request-changes` `{item}` | `changes_requested`: records that a person sent the open pull request back |
| `POST /v1/work/mark-merged` `{item}` | `merge_marked`: records that the pull request was merged upstream, and closes the item as merged. Refused while upstream shows the request open; the item keeps who recorded it, and a later open or closed-unmerged status reopens it into Needs you as `merge_disputed` |
| `POST /v1/work/rate-summary` `{item, attempt, accurate}` | `summary_rated`: marks the summary the attempt handed off accurate or not |
| `POST /v1/work/take` `{item}` | `taken`: assigns the item to the caller. See [Assignees](#assignees) |
| `POST /v1/work/reassign` `{item, to}` | `reassigned`: assigns the item to `to`, `{"person": name}` of the caller's team (`not_member` otherwise), `{"agent": name}` of a team agent not revoked (format 13), or to nobody with `null` |
| `POST /v1/work/steer` `{item, attempt, text}` | `steered`: a note to the agent holding `attempt` |

A person's token can also read the team's work. These calls write nothing:

| Call | Answers with |
|---|---|
| `POST /v1/work/fix-check` `{item, note?}` (person token) | Has an agent fix the check that fails on the item's open request: `{fix, opened}`, where `opened` is false when a fix was open already. See [Asking for a fix](#asking-for-a-fix). Format 64 |
| `POST /v1/work/fix-main` `{source, repo, note?}` (person token) | The same for a repo's red default branch |
| `GET /v1/work/queue` | My queue: every item that waits on the caller, oldest wait first, then lower tier, as `{item, title, work, stage, needs, wait, tier, since_ms, root, assignee}`, with `count` (the whole queue) and `at`. `?limit=` trims `queue` to its first entries: 200 by default, at most 1000. `wait` is `proposal`, `question`, `failure`, `review` or `other`; an item whose reason changes starts a new wait from that record. An item a person snoozed or parked is left out while that wait continues (see [Card actions on My queue](#card-actions-on-my-queue)). `since_ms` is null for a wait the tracker did not see begin (it started before a snapshot), and those come first, since they are older than any known start. An item assigned to a person is only in that person's queue; anything else waiting is in everyone's. Person tokens only |
| `GET /v1/work/items` | Every item, in id order, as `{item, title, work, stage, needs, tier, parent, root, held_by, flagged, assignee, closed}`, and `at`, the log offset the answer reflects. `?stage=needs_you` (or any stage, such as `ready`, `held` or `blocked`) lists only that stage; a stage that does not exist is a `400` |
| `GET /v1/work/items/{item}` | The item as the fold holds it, with its `stage`, `needs` (why it waits on a person, or null), `waits_on` (the items it waits for) and, for a root with a request, its [`lane`](#risk-lanes) |
| `POST /v1/work/admission/preview` `{project}` (a person's token) | `{project, waiting, items: [{item, title}], more}`: the project's imported roots that wait in Triage with no children, so no agent work is queued for them; at most 200 listed, `more` when there are others |
| `POST /v1/work/admission/backfill` `{project, items}` (a person's token) | Gives each named root the `proposed` triage and augment items `admit` writes, `<root>-t` and `<root>-a`, if it still waits. `{created: [{item, queued}], skipped: [{item, why}], failed: [{item, why, written}]}`; `why` is `already_queued`, `decided`, `closed`, `other_project`, `not_imported` or `unknown`. 1 to 200 roots. See [ingest setup](ingest-setup.md#what-admit-and-propose-do) |
| `POST /v1/work/pools/request` `{request, supervisor, project?, count}` (a person's token) | `pool_requested`. Asks a supervisor for `count` workers, 0 to stop its pool. The supervisor must have polled with a project binding; `project`, when given, must be that binding (`wrong_project`); `unknown_supervisor` and `supervisor_not_bound` otherwise. A request id already recorded is `duplicate` and starts nothing. [Format 34](upgrades.md#formats) |
| `GET /v1/work/pools` (a person's token) | `{supervisors: [{supervisor, project, online, seen_ms, live, target, paused, busy, request}], at}`: each supervisor that polled since the tracker started or was asked, whether it polled in the last minute, its pool as it last said, how many of its workers hold work, and its latest request with the answer (`ack`) |
| `POST /v1/work/pools/poll` `{project?, live, target, paused?}` (a supervisor's token) | The supervisor says it is online, with its binding and pool; the answer is `{request}`, its latest request not yet answered, or null. `kbl-mcp` polls every 5 seconds |
| `POST /v1/work/pools/ack` `{request, applied, reason?, live}` (a supervisor's token) | `pool_acknowledged`, once, for the supervisor's latest request. [Format 34](upgrades.md#formats) |
| `GET /v1/work/eligibility` | Why each agent that asked for work since the tracker started gets none: `{ready, paused, agents: [{agent, asked_ms, stale, project, steps: [{constraint, left}], eligible, first_unmet}], at}`. `steps` narrows the ready set one constraint at a time, in the order claims test them (`blocked`, `line_stopped`, `refused`, `assigned_elsewhere`, `review_lane`, `review_full`, then the filter's `project`, `repo`, `kinds`, `tiers`, `capabilities`, `fit`, `facets`, `excluded`); `first_unmet` is the first that leaves none, `none_ready` with nothing ready, and `claims_paused` or `revoked` ahead of any. `stale` is true when the agent last asked over ten minutes ago. Person token |
| `GET /v1/work/agents` | The names of the team's agents an item can be assigned to, as `{agents}`: the token file's, and those added with `kbl-tool agent add` and not revoked. The dashboard's assign picker lists them |
| `GET /v1/work/items/{item}/history` | The records about the item, oldest first, each as `{offset, record}`: every record that names it, and those that point at it (a link to it, a prerequisite that created it or waits on it, a triage answer that calls it a duplicate). One answer holds at most 500 records and reads at most 20,000; `next` is the offset to pass as `?from=` for the rest, or null at the end of the log. A `from` past the end of the log is an empty answer with `next` null. A record the fold refused carries `rejected` with the reason, as of `at`, the log offset the tracker's state has reached |
| `GET /v1/work/items/{item}/provenance` | A merged root's [provenance statement](#provenance): an in-toto statement for the commit its request merged as. `409` with `not_merged`, `not_a_root`, `no_commit` or `unknown_item` when there is none |
| `GET /v1/work/items/{item}/retro` | A [retro](#retro) as a person decides it: `retro` is its note (repo, signals, count, threshold, `group`, `proposal`), and `said` has one entry per signal record, oldest first, with its `text` and, for a `review_comments` record, its `pr` and `comments`. A record retention trimmed has neither. `409` with `not_retro` for any other item |
| `GET /v1/work/metrics/time-to-human` | Time to first human action over the last `?days=` days (default 30, from 1 to 366), for the team: `stats.count`, `p50_ms` and `p90_ms` of the waits a person ended in the window, the same per reason in `by_kind` (`proposal`, `question`, `failure`, `review`, `other`), `open` (items waiting now with no person action yet) and `oldest_open_since_ms`. `truncated` is true, with `complete_since_ms`, when the oldest finished waits were dropped past the 20,000 kept, or the tracker restored its state from a snapshot, and the window reaches back before what the fold has seen. Open waits are not in the percentiles. See [Time to first human action](#time-to-first-human-action) |
| `GET /v1/work/metrics/summary-trust` | How often the summaries people marked were marked accurate over the last `?days=` days (default 30, from 1 to 366), for the team: `stats.rated` (attempts whose standing mark was written in the window), `accurate`, `not_accurate`, `accurate_permille` (null with nothing rated), `unrated` (finished attempts with no mark now, whatever the window), `min_sample` (10) and `undated`. A person only. See [Summary trust](#summary-trust) |
| `GET /v1/work/lines` | Each repo's [line](#stopping-the-line): `{lines: [{target, on_main_red, stop, waiting, history}], at}`. `stop` is `{cause, reason, at, at_ms, fix?}` while the line is stopped, `waiting` counts the items it holds back now, and `history` lists the last 20 stops with when and why each ended. Person only |
| `GET /v1/work/incidents` | The [incidents](#incidents) that started in the last `?days=` days (default 30, from 1 to 366), only in `?env=` when given, only unresolved with `?open=true`: `{days, count, incidents: [{source, id, env, repos, started_ms, resolved_ms?, url?, title?, at, at_ms, attributed?, suspects: {window_hours, roots, left_out}}], at}`, newest first, at most 100. Each suspect is `{item, title, pr?, lane?, deployed_ms, sha, architecture?: {at, counts}}` |
| `GET /v1/work/metrics/lanes` | The [risk lanes](#risk-lanes) over the last `?days=` days (default 30, from 1 to 366), for the team, with the [baselines](#baselines) counted `?within=` days after each merge (default 14, from 1 to 90): `stats.lanes`, per lane, `merged` (requests merged in the window, by the lane they had), `would_merge` (those a low-lane auto-merge would have taken), `open`, from format 53 `deployed`, `rolled_back` and `reverted` among the merged, from format 60 `escaped` (those a person named the cause of an [incident](#incidents)), and `disagreed` and `would_merge_disagreed`, the merges whose [disagreement](#risk-lanes) signals show the lane misjudged them; `stats.disagreed` lists those merges and `stats.gates` each repo's gate for a lane-based merge; `open` lists each open root with its lane; `rules` the repos' rules; from format 57 `auto_merge`, each repo's [auto-merge](#auto-merge) with the kill switch's last trip, and `due`, the roots a lane-based merge would merge now with their request and head. Person only |

An unknown item answers `409` with `why: unknown_item`, like the agent calls.
A path that is not a valid item id is a `400`.
The other calls in this section follow the same rules as the agent tools: the
fold checks each record before it is appended, and a refusal is a `409` with a
`why`.

#### Feature spaces

A [feature](design/feature-spaces.md) is a root a person creates, with a spec link, a thread, committed rulings and
proposals. These calls need a person's token and a log at [format 30](upgrades.md#formats). Each checks the caller's
role before it writes, and a refused call writes nothing: `403` with `why` naming what the call needs, or `409` with the
fold's reason. The caller's role is their grant on the org log, or `org_admin` for an org admin's token. A person of
the team's token file with no grant is `org_admin` when the tracker runs without an org log, as `/v1/me` says, and
has no role when it has one.

| Call | Records | Who |
|---|---|---|
| `POST /v1/work/features` `{title, repo, source?, owner?, upstream?, items?, max_depth?}` | `feature_created`. Answers with the new `item`. `source` defaults to `github`, `owner` to the caller and must be in the team, and the budget to 60 items and depth 4, at most 200 and 6 | Triager or above |
| `POST /v1/work/features/get` `{feature}` | None. The page's data: `title`, `owner`, `spec`, `published`, `thread` (each entry with its `text`), every ruling in `rulings`, the ruling set's numbers in `current`, `proposals`, `version`, `built` (the commit panel's list, see below), `closed` and the `light`. A published commit carries `digest` once ingest has stored a copy of its file, and an upstream proposal carries `source_change` when its comment was edited or deleted, and `writebacks` lists each committed ruling's comment on the upstream issue as queued, posted (with its link) or failed (with the reason). `viewer` says who the caller is and what the same checks the write routes run would let them do (`person`, `role`, `owner`, `decide`, `comment`, `propose`, `close`, `retry`). The dashboard uses it only to turn buttons on or off; the routes decide again on every write | Any person of the team |
| `POST /v1/work/features/mine` `{}` | None. `{features, truncated, role, create}`: `role` is the caller's role in the team and `create` whether they may create a feature (a triager or above), which the dashboard reads to show New feature. `features` is the ids of the open features the caller owns, is assigned unfinished work under, or may decide (an org admin, the owner, or a decider whose grant covers the feature's repo), in id order, at most 200. Home joins it with the fold's rows for the lights | Any person of the team |
| `POST /v1/work/features/owner` `{feature, owner}` | `feature_owner_set` | Team admin or above |
| `POST /v1/work/features/spec/link` `{feature, repo, path}` | `spec_linked` | A decider |
| `POST /v1/work/features/docs/get` `{feature}` | None. The Artifacts tab's data: the linked docs with what ingest last read of each, the rels by hand and the ones read from the files, references to files no one linked, item links, edges with their reasons, dismissals, the open `analysis` item, the link `proposals` (each open one with `refused`, the reason an accept would be refused now), `code` (per repo the call graph in force with its commit and counts, the last failed read and its code, the analysis in force and whether it is current; the code links with who made each and the proposal it came from; and the code overlaps), the `flows` (each flow doc's bound steps, the linked doc each names and the items that change it at their recorded stage, with one `status` for the step: `no_items`, `not_started`, `in_progress`, `blocked` or `done`) and the viewer's rights, `decide_links`, `code_link` and `code_search` among them. A flow doc's read counts its bound steps as `nodes`. Paths, counts and codes only, never a file's text | Any person of the team |
| `POST /v1/work/features/docs/link` `{feature, doc_kind, repo, path, title}`, `.../docs/unlink` `{feature, doc}` | `doc_linked`, `doc_unlinked`. The repo must be one the team's work already names (`unknown_repo`) | A decider |
| `POST /v1/work/features/docs/save` `{feature, doc, base, text, mode, return?}` | None yet. Keeps `text` (at most 256 KiB) in the tracker's memory for at most 10 minutes, sets a `kbl_save` cookie and answers `{authorize_url}`, GitHub's page where the person lets the KBL App act for them. `base` is the commit the draft was read at, or the head of the person's own pull request with `mode: update_pr`. When GitHub sends the browser back to `GET /v1/docs/save/callback`, the tracker writes `doc_save_requested` as the person, commits the text to `kbl/<feature>/<doc>-<slug>` and opens or updates the pull request with the person's own GitHub token, then writes `doc_saved` or `doc_save_failed` (`conflict`, `no_access`, `no_grant`, `expired`, `refused`) and sends the browser to `return` with `saved=<n>` or `save_error=<code>`. The token is never stored. One save of a doc per person every 10 seconds, and 30 an hour per person (`429`). `404` `save_off` unless the tracker has a save file | A triager or above |
| `POST /v1/work/features/docs/rel` `{feature, from, to, rel}`, `.../docs/rel/remove` `{feature, rel}`, `.../docs/items` `{feature, item, doc, role, section?}`, `.../docs/items/remove` `{feature, item, doc}` | `doc_rel_added`, `doc_rel_removed`, `item_doc_linked`, `item_doc_unlinked` | A triager or above |
| `POST /v1/work/features/edges/add` `{feature, item, on, why?}`, `.../edges/remove`, `.../edges/dismiss`, `.../edges/restore` `{feature, item, on}` | `edge_added`, `edge_removed`, `dependency_dismissed`, `dependency_restored` | A triager or above |
| `POST /v1/work/features/analysis/request` `{feature}` | `analysis_requested`. Opens an `analysis` item under the feature if none is open, paid from its budget; the first publish of a spec opens one too | A triager or above, or a decider |
| `POST /v1/work/features/analysis/accept` `{feature, proposal}`, `.../analysis/reject` `{feature, proposal, reason}` | `analysis_accepted`, `analysis_rejected`. An accept checks the proposal again and adds the edge, item link, doc or rel it names, with the proposal's number; one that would now close a loop is `cycle`, and a decided or confirmed one `proposal_closed`. A reject needs a reason | A triager or above |
| `POST /v1/work/features/code/link` `{feature, item, repo, symbol}`, `.../code/unlink` | `item_code_linked`, `item_code_unlinked`: the item changes the code symbol (a SCIP symbol, at most 256 bytes, no control characters), in a repo the team's work names (`unknown_repo`). At most 50 symbols an item and 1000 a feature (`limit_reached`). Each change moves the feature's links version, so ingest analyses the links again | A triager or above |
| `POST /v1/work/features/code/symbols` `{feature, repo, query}` | None. At most 50 symbols of the repo's call graph in force whose full symbol or short name starts with `query` (at most 256 bytes), with the file and line of each, as `{repo, index, symbols}`; `index` is null while the repo has none. 60 searches a minute a person (`429` with `Retry-After`) | A viewer or above |
| `POST /v1/work/features/code/slice` `{feature, repo}` | None. The stored slice of the analysis in force for the repo, as `{repo, digest, slice}`, or `slice: null` before ingest has analysed the links: the nodes out to two calls from the linked symbols, the calls between them, each code edge's call path, the linked symbols not in the graph and what was left out | Any person of the team |
| `POST /v1/work/code/architecture/history` `{repo, before?, limit?, at?}` | None. A repo's [architecture changes](#architecture-history) newest first, with their counts, commit, time and the roots merged since the change before, or with `at` one change and its delta read back from the log | Any person of the team |
| `POST /v1/work/features/spec/publish` `{feature, commit, covers?, resplit?}` | `spec_published`: the spec is ready to build at `commit` (40 lowercase hex digits), and `covers` lists the ruling numbers it writes in (at most 40, each a ruling the feature has). The first commit after a link opens a `split` item, and from format 31 an `analysis` item too; `resplit: true` opens another split for a later commit. The answer carries `split`, the new item, or `split_refused: "over_budget"` when the budget could not pay for it. The publish still lands. From format 43 it needs ingest's read of that commit of the spec file with every requirement naming its proof, and is `409` `spec_unread`, `unproven` or `unknown_proof` otherwise ([spec editor](design/spec-editor.md#requirements-and-their-proof)). From format 52 a spec that asks for the EARS shapes is `409` `unshaped` while a requirement in it is in none ([spec editor](design/spec-editor.md#requirement-shape)) | A decider |
| `POST /v1/work/features/thread` `{feature, kind, text, reply_to?}` | `thread_entry`, numbered by the tracker. `kind` is `comment` or `question` | Reviewer or above |
| `POST /v1/work/features/thread/resolve` `{feature, entry}` | `thread_resolved` | A decider |
| `POST /v1/work/features/rulings/commit` `{feature, title, text, expected_version, affects?, from_proposal?}` | `ruling_committed`. `from_proposal` writes the ruling an accept reserved, when its own did not land. With a spec linked it also opens a `spec_update` item | A decider |
| `POST /v1/work/features/rulings/supersede` `{feature, supersedes, title, text, expected_version, affects?}` | `ruling_committed` with `supersedes` | A decider |
| `POST /v1/work/features/rulings/propose` `{feature, title, text}` | `ruling_proposed` | Reviewer or above. A person's proposal has no source; an agent's comes from the agent routes above. A person has at most 5 open, and 20 in all (decided ones still count), on a feature, and people together at most 30 open (`limit_reached`), apart from the agents' and upstream's open room. Every kind shares the 500-proposal list, so filling it takes 25 people at their share. `feature_propose_ruling` calls it |
| `POST /v1/work/features/proposals/accept` `{feature, proposal, expected_version, text?, affects?}` | `proposal_accepted` and `ruling_committed`, in one append. `text` commits an edited text; the proposal keeps its own | A decider |
| `POST /v1/work/features/proposals/reject` `{feature, proposal, reason}` | `proposal_rejected` | A decider |
| `POST /v1/work/features/stale` `{feature, items, why}` | `item_marked_stale`. Marks built items stale by hand | A decider |
| `POST /v1/work/features/budget` `{feature, items?, max_depth?}` | `feature_budget_raised`. `items` is the tree's total, as at creation, and `max_depth` the depth; either may be left as it is. Answers with the totals now | The owner, or team admin and above |
| `POST /v1/work/features/close`, `.../reopen` `{feature, reason}` | `feature_closed`, `feature_reopened` | The owner, or team admin and above |
| `POST /v1/work/logins` `{login, source?, person?, user_id?}` | `login_challenge`; with `person`, `login_mapped` (org admin only, the person in the team, and `user_id`, the account's numeric id, is required: `gh api users/<login> --jq .id`). Answers the code once. At most 3 pending codes for a person |
| `POST /v1/work/logins/remove` `{user_id or login, source?}` | `login_unmapped`. The mapped person or an org admin |
| `POST /v1/work/logins/get` | None. The team's mappings and the caller's pending challenges, without codes |
| `POST /v1/ingest/decide`, `POST /v1/ingest/logins/prove` | Ingest token only. The relays for `/decide` and `/kbl-link`; they need the org log |
| `POST /v1/work/features/rulings/writeback/retry` `{feature, ruling}` | `writeback_retried`. Puts a failed [write-back comment](#running-the-ingest-worker) back in ingest's queue; at most 5 times for a ruling | The owner, or team admin and above |

An agent holding an item under a feature may propose a ruling and leave findings. Both are written by the agent routes
and bound to what the agent holds: the proposal's `source` names the agent from the token, the item and the attempt,
and the fold refuses one whose item the writer does not hold on that attempt. A proposal commits nothing and a finding
changes no light; only a decider's accept commits. Each agent has at most 3 open proposals on a feature, agents together
at most 30 open, and one agent makes at most 20 in all, so a decider's queue stays short and one agent cannot use up
the room. A reject or accept frees open room, not the agent's share. A proposal stays open and decidable after its agent's claim ends, its item closes or the ruling set moves, and a
decider sees the rulings that landed since. An agent writes `finding` entries, at most 5 an attempt, 20 in all, and
100 unresolved on a feature (resolving one frees room), and they never hold the light. The tracker proposes and words nothing itself.

Ingest feeds a feature from upstream in three ways, and writes nothing that rules. For each published commit of a linked
spec it reads the file at that commit (at most 256 KiB of UTF-8, in a repo its rules name), stores a copy by content
hash and records the hash as the commit's `digest`, so the page can show the bytes of the commit even if the branch moves.
A file that is gone, too big or not text leaves the commit without a copy; the light does not read it. On the feature's
upstream issue (the one named at creation), a comment that someone with write access marked with the `rocket` reaction
becomes a proposal that names its source: the comment's link, its author, the account that added the marker and the
digest of the body. Its title is the comment's first line and its text the comment, as written, with known secret shapes
cut and a note when it was cut for length. Ingest never words, ranks or suggests a ruling. A comment is proposed once,
even after a decider rejected it, and our own comments are never proposed. If the comment is later edited or deleted,
the proposal keeps its text and shows that its source changed. A rocket counts only if it came after the comment's last
edit: when the author edits a marked comment that is not yet proposed, the writer rockets it again. A feature takes at
most 10 open upstream proposals, and at most 20 in all from one marking writer, counted apart from the agents'. A
rejection frees open room and never a writer's share, and one writer's share does not stop another's. One poll adds at
most 5 to a feature, 20 in a repo and 100 in all. A closed
feature is not read, and a repo the worker's rules do not name is neither read nor fetched from.

Publishing is a person's act: an agent can neither publish nor move the published commit. A ruling is **covered** once
some published commit lists it in `covers`, and the light stays red while a current ruling is not. The `split` item
is claimed like any other. The agent reads the spec at the commit (its `feature.spec` block and the context entries
`spec` and `published`), posts `split` children with `work_post`, and completes. The children draw from the feature's
budget and obey the depth cap, and one with an unfinished dependency is Blocked. Later commits open no split unless
asked, so a typo fix does not send an agent to read the spec again. A feature keeps its newest 200 published commits;
the oldest leaves and what it covered stays covered.

A committed ruling opens a `spec_update` item under the feature when a spec is linked. Its context entry `ruling` is the
ruling's text, and `spec` and `published` point at the file and the newest published commit. An agent edits the spec in a
pull request, links it with `work_progress` and completes; a person reviews and merges it, and KBL never merges. The
item is done when its agent completes, since the tracker follows the request of a root and not of a child. Publishing
the merge commit with `covers` is what turns the light back from red. A ruling committed before a spec is linked opens
no item, and neither does one the budget cannot pay for, which also turns the light red as over budget. The person then
writes the ruling into the spec themselves and publishes with `covers`.

A decider is the feature's owner, a team admin or org admin, or a person granted `decider` for the feature's repo
(`source:repo`, such as `github:GetFelix/felix`). A grant with no repos covers every source of the team. The member
role alone adds nothing: a viewer who is a decider still cannot answer a question. A caller who may not decide gets
`403` with `why: decider_required` and nothing is written. An agent's or ingest's token gets `403` on every call here.
Without an org log, every person of the token file is an org admin.

The grant is a `role_granted` record with role `decider` on `org.events`, at org format 4 (an org admin raises it with
`format_raised`). It sits beside the member's role and a later role for the person leaves it alone. Leaving the team
ends it.

`expected_version` is the `version` the person read. If a ruling landed since, the commit or accept is `409`
`rulings_moved`, writes nothing, and the answer carries the set as it is now in `version`, `rulings` and `current`.
A supersede of a ruling that is not current is `409` `not_current`. Every write to a closed feature but a reopen is
`409` `feature_closed`; reading still works. A body with a field the call does not take is a `422`. Titles, texts and reasons have known secret shapes
replaced with `[redacted]`, as a note does.

##### Stale work

A ruling does not make built work stale by being committed. The decider says which items it invalidates in `affects`
(at most 100). The default is none, so a wording fix touches nothing. `features/get` lists in `built` the claimed
items under the feature whose built-on version is older than the current set, with their stage, for the commit panel
to offer. None of them is ticked. An item is **stale** when an `affects` or `features/stale` named it and its `rework`
item is not done. Which version it was built on never makes it stale.

The fold refuses the whole record with `409` `bad_affects` when a listed item is outside the feature, was never
claimed, was dropped, is itself a `rework` item, already has an open rework, or repeats, and with `409` `over_budget`
when the feature's budget cannot pay one item each, so no ruling is committed with half its list. Otherwise each item
gets one `rework` item beside it, a child of the same parent at the same depth, accepted and claimable by any
agent that fits. It draws from the feature's budget like any child. Its context holds `ruling` (or `marked`, for a
hand marking) with the text that changed it, `replaced` with the ruling a supersede replaced, and `so_far`, the stale
item's last decision. Its claim reply names the stale item in `rework_of`. A held claim is not taken away: the attempt
finishes, and the item shows stale at once.

When the rework is done, or a person closes it as done or dropped, the item stops being stale. If the rework was closed
some other way, the item stays stale while it is wanted and a new `affects` or marking can name it again. An item that
is dropped is no longer stale, and its rework no longer holds the light. The light reads both: a stale
item or an open `rework` item holds it red, and a `rework` item is not counted as the feature's work.

`features/budget` raises the work budget a feature has. It never lowers it, and it refuses a total above 200 items or a
depth above 6. Those ceilings are constants of the tracker's build.

An accept folds both records before it writes either, so a refusal of the ruling leaves the proposal open. Felix
answers a written batch whole, but after a lost answer it may hold only the `proposal_accepted`. The tracker keeps the
ruling in memory. Before each of its later writes, and on any call once its state matches the log again, it looks for
that `proposal_accepted` at the offset the accept expected, and if it is there it writes the ruling first. So nothing
this tracker writes lands between the two. If the fold refuses the ruling by then, for example because another tracker
closed the feature, or the log holds something else at that offset, the tracker drops it; it never fails the call that
found it. If the tracker stops, or another one takes the lease, before the ruling is written, the proposal's number
stays reserved: the light is red, other commits are refused with `bad_number`, and a decider finishes it with
`rulings/commit` and `from_proposal`.

Ready records carry a stamp. When the tracker sees an item become Ready it
publishes a record, and a record that is not the newest for its item (a tier
changed, the tracker restarted, the item was closed or blocked meanwhile) is
acked and skipped when it is delivered. When Felix hands an item to a second
agent while the log still shows the first as holding it, the claim lapsed: the
tracker writes `released` with the reason `lapsed`, then the new `claimed`.
The log is the truth for holds. Before each call the tracker checks that the log
still shows the agent holding the item. If a person closed the item or the
attempt, or another agent took it, the agent's next `extend`, `complete` or
`release` answers `lost`.

Memory can miss a record another writer appended, for example a release a
broker failover wrote. So before it hands a held claim back to its agent (a
`work_next` that answers `resumed`, or an `extend`), the tracker reads the log
from the end of its state. If the log's end moved (a record landed, a new
leader's blank start, or a failover that cut the end short), it rebuilds from the log
and checks the hold again, as after a refused write: `work_next` then answers
from the rebuilt state, and `extend` answers 503 so the agent calls again and
hears `lost` if the hold ended. A new claim needs no read, since its `claimed`
record is written only if nothing landed after the state's end. The read sees
where the log ends, not what it holds, which is why the tracker needs
acknowledged records to stay put ([What Felix must guarantee](#what-felix-must-guarantee)).

A Raft shard also writes entries of its own as it forms or changes leader. They take offsets and hold no record, so
a conditional publish can be refused with nothing new on the log. The tracker then reads the log again, renews its
lease and sends the write again, up to three tries in all. If the read shows a record it did not have, the call
fails with `work.events moved under this write; try again`.

When Felix answers an extend with `stale_claim` (it no longer has the
delivery), the tracker renews its lease by version before it answers `lost`.
Felix runs the lease out by its own clock, so a broker whose clock runs fast
can let another tracker take the lease and the claim while this one still
believes it holds them. If no renewal sent after the refusal is granted, or the grant retook a lease
that had run out, the extend answers 503
and the agent calls again, reaching whichever tracker holds the lease. This
assumes that over one lease, the clock of the broker holding the lease entry
runs ahead of the tracker's by less than the margin the tracker keeps before its
lease runs out, where it stops writing: 7.5 seconds at the default 15-second
lease.

The tracker settles a delivery in Felix only when it
still stands behind that exact delivery for that agent, because a group ack
names an offset, not a delivery: a stale holder's late call cannot ack the next
holder's.

A nack names an offset too. An agent that stalled past the visibility can
release at the moment Felix hands its record to the next poller, and its nack
then takes that poller's lease as well. So a delivery that was polled before the
last holder's hand-back ended is not turned into a claim. The record is free
again, or lapses, and the next poll claims it. Without this the new holder
would be claimed, lose its delivery at once and be lapsed while it worked.
The hand-back runs to its end even when the caller's request is dropped, and
no other call ends it early. If the task sending the nack panics, the hand-back
still ends, so the item can be claimed again once the old lease lapses and Felix
hands the record out.

Felix dead-letters a ready record after five handouts, and the tracker is not told. So a Ready item
whose record has stood for six visibility periods gets a new record with a new stamp; the old one,
if it is still in the lane, is acked when it is delivered.

A sweep (every few seconds) writes `released` with the reason `lapsed` for a
hold whose delivery the tracker no longer has, or that has not been extended
for the visibility period, so the item is Ready without another agent having to
poll.

After a restart the tracker takes back, for each agent the log shows holding,
the delivery Felix still has for that name. It polls the lane the item was
published on, where Felix hands a member its own deliveries before new work,
and stops at the first record that is the agent's item or another Ready item.
Other lanes are polled only when the item was not found there.

Each poll that hands out a record counts as a delivery attempt in Felix, and
Felix dead-letters a record after five. So:

- A restart costs a held item nothing when Felix still has its delivery:
  from Felix 0.8 a member that takes back its own delivery gets the same
  attempt, not a new one (Felix #2647).
- The backlog of Ready records costs nothing when the held item is found.
- When an agent's delivery is gone, the first Ready record of each lane polled
  costs one attempt, once.

If Felix answers that the delivery is not there, the hold is released at once,
and until then `work_next` answers that the agent has no current claim.

If a poll fails instead, for example during a ready-lane failover, the hold is
kept. The tracker tries again in the background after each sweep, and on the
agent's next `work_next` or `extend`, skipping the lanes that already answered.
Those calls answer 502 while Felix still fails, so the agent calls again rather
than stopping work. A hold the tracker could not look for is freed one
visibility period after the first failure, when Felix has let the delivery lapse
as well.

The tracker is the only writer, and it holds that role with a lease: a key in
the `work.tracker` cache, written with a time to live and renewed every third
of it, starting as soon as the team serves. Renewal runs on its own timer and
keeps the lease apart from the item state, so neither a sweep nor an append
waiting on a slow Felix call delays it. Each lease put or read
gives up after 3 seconds, so one hung put still leaves two more renewals before
the lease runs out. Writes pause until the next renewal lands, because the
tracker stops writing when half the lease or less is left. A renewal that Felix
refuses while the lease entry cannot be read counts as a failed renewal, not a
lost lease: a slow Felix may have applied an earlier put of ours late. Teams start one after another, so a
team's lease can lapse (run out without a renewal) before it serves. The
tracker then renews its own entry if Felix still has it, and otherwise
takes it again, unless another tracker took it meanwhile. After taking it
again, the tracker rebuilds its state from the log before it writes, since the
other tracker may have written, and then renews the lease by version, so the
grant comes after the read. The same holds for the lease taken at start. A team whose tracker cannot renew answers 503
on its routes, stops renewing after ten seconds, and checks the lease before
each append. The process exits when no team holds its lease; with one team,
that is ten seconds after it lost it.

A lease put can land in Felix while its reply is lost, for example when it
times out on the tracker's side. The tracker then still has the old version,
and its next renewal by that version would be refused. So when a lease put is
refused or gets no answer, the tracker reads the lease entry. If the entry
names this tracker, it takes the entry's version as its own and renews by it.
Each tracker names itself with a random token drawn at start, so it never
mistakes another tracker's entry for its own. If its view of the lease had
already run out, the entry may come from a retake that landed after another
tracker held the lease, so the tracker treats it as a retake: it reads the log
again and confirms the lease by version after the read before it writes. If
the entry runs out between the read and the renewal, the renewal is refused
and the tracker takes the lease back with Absent, again as a retake. This holds
for team and org leases, and for the lease taken at start.

A tracker paused past its lease can wake up still believing it holds it, so
the lease is not enough on its own. Every append also names the offset it
expects to land at, the one after the last committed record this tracker read,
and Felix refuses it if anything else was given that offset first. After a
refusal, or a write whose answer was lost, the tracker reads the log again and
then writes nothing more until Felix renews its lease by version. The renewal
must come after the read, so no other tracker can have written in between.
Taking the lease again does not count: that grant comes before the read, so the
tracker reads and then renews by version. Until then no write goes out, even
from a call that started before the refusal. If
another tracker holds the lease, the grant fails and the tracker stops
writing. If the lease is still its own (a new shard leader moved the offset,
say), the write can go through. A refused team write answers 503 ("try
again"). An org write reads the log, checks the lease and retries by itself,
up to three times. Every write also needs the lease to stand for another
write's time limit, and an org write gives up with 503 once the lease it
started on runs that short, so it never keeps the renewal waiting. The next offset always comes
from a read of committed records, never from the refusal: the refusal's tail
counts offsets given to records that are not committed yet, and writing past
one would skip a record the tracker never read.

The tracker keeps no Felix call under its main lock, and every call has a
10 second limit, so one slow call stalls the agent that made it and nobody
else. If a write to `work.events` fails, the tracker rebuilds its state from
the log before it serves again, and refuses with 503 while it cannot.

**Connection cost.** The broker reclaims a member's deliveries only in a
connection's first poll, so each active agent has a QUIC connection of its own
to the broker, opened on its first call and closed after ten minutes without
one. A connection that fails is opened again with a fresh token on the next
call.

#### Flagging an item for a person

`POST /v1/work/flag` moves an open, accepted item to Needs you by hand, when
it needs something only a person can give before an agent works on it.
Agents do not get it from `work_next` until a person calls
`POST /v1/work/unflag`. Its reason in Needs you is `flagged`. It is the
opposite of parking on the dashboard, which takes an item out of your queue:
a flag puts it in, in front of every person in the team, and it is a record
on the log.

- If an agent holds the item, the agent keeps it. The item stops in Needs you
  once the attempt finishes or is released.
- If the item also waits for another reason (a question, a failed check, a
  budget), that reason is the one shown. Unflag clears only the flag; the
  other reason still needs its own answer.
- Flagging a flagged item, or unflagging one that is not flagged, is refused
  with `no_change`, so a call that moved nothing says so. So is flagging an
  item nobody has accepted: it waits for a person in Triage already. A closed
  item is refused with `closed`. Reopening an item clears the flag.
- A finished attempt on a flagged item shows in Needs you, not In review,
  until the flag is cleared.
- The dashboard has Flag for a person and Unflag in the item panel and the
  bulk bar, and palette commands for both. They send these routes with your
  token; a refusal such as `no_change` shows with the tracker's reason. They
  ask no confirm, since each takes the other back, with one exception.
- An item an agent released with `why: waits_on_person` or
  `waits_on_outside` is flagged too. Its Needs you card shows the release's
  reason, and unflagging it asks first unless a block still holds it, because
  the next agent would claim it. After `waits_on_outside`, the card and the
  panel offer Block until first: it sends `/v1/work/block` and then
  `/v1/work/unflag`, so the item is never claimable in between. This needs a
  log at format 16.
- `flagged` is a record of [format 7](upgrades.md#formats). Until a person
  raises the log to 7, both calls are refused with `format`.

#### Blocking an item

An item can wait on something no agent can fix: an outside resource that is
unavailable (Azure credit at zero until a date), a person who is away, a
release freeze. `POST /v1/work/block` holds it back from every agent:

```bash
curl -X POST "$TRACKER/v1/work/block" -H "authorization: Bearer $PERSON_TOKEN" \
  -H 'content-type: application/json' \
  -d '{"item": "a1", "resource": "azure-vms", "until_ms": 1795305600000, "reason": "Azure credit is $0 until 11/21"}'
```

- `reason` is required and shown on the card and in the item panel.
  `resource` names what it waits on, such as `azure-vms` (letters, digits,
  `-`, `_` and `.`, up to 64). `until_ms` is when the block ends by itself:
  after the record and at most a year out. Give a time, a resource or both.
  With a resource and no time the block lasts until a person calls
  `POST /v1/work/lift-block`.
- `work_next` and `work_peek` skip a blocked item on every path: the lane, a
  filtered call, a call among several roots, and an item assigned to the
  caller. Nothing is written for it. The item keeps its stage (Ready) and its
  place; the board shows the block on the card.
- A time ends a block with no record and no background job. Whoever hands out
  work checks the clock, and the fold refuses a claim made before the time,
  so a restart gives the same answer.
- If an agent holds the item, the agent keeps it. Once the attempt is
  released it waits for the block like any other item.
- Setting a block that is already set, or lifting one that has ended or was
  never set, is refused with `no_change`. A block with no time and no
  resource, a time in the past or over a year out, an empty or over-long
  reason, or a resource name that is not plain is refused with `bad_block`.
  A closed item is refused with `closed`. Reopening an item drops its block.
- Only a person sets or lifts a block, with a person token. The tools are
  `block_item` and `lift_block`.
- `block_set` and `block_cleared` are records of [format 16](upgrades.md#formats).
  Until a person raises the log to 16, both calls are refused with `format`.
- Blocks are per item, and one call lifts them by resource.
  `POST /v1/work/lift-resource` with `{"resource": "azure-vms"}` (the tool is
  `lift_resource`) writes one `resource_lifted` record that ends every block
  that still holds and names exactly that resource, and nothing else: a block
  on another resource, a block with only a time, a block that already ended
  and a closed item are left as they were. The name is compared as written,
  so `Azure-VMs` is another resource. A call that would lift nothing is
  refused with `no_change`, an empty or over-long name with `bad_block`, and
  only a person may call it. It is a record of [format 20](upgrades.md#formats).
  Agents that say which resources they have: see
  [What the work needs](#what-the-work-needs-and-what-an-agent-can-do).

#### Related items

A relation links two items without ordering them. Unlike a dependency
(`linked`), it never holds either item back: both stay claimable whatever
state the other is in, and no stage, claim or `work_next` choice reads it.
Use it for "schedule these together", such as two items that should run on the
same machines.

- A person writes it with `POST /v1/work/relate` or the `relate_items` tool
  (`{item, to}`), and removes it with `/v1/work/unrelate` or `unrelate_items`.
  It goes both ways, so relating `a` to `b` is the same as relating `b` to `a`.
- It is shown on both cards as `Related: felix#376` and in the item panel under
  Related. The item read (`GET /v1/work/items/{item}`) lists `related`.
- An agent cannot write one. It proposes a relation by naming `related` in its
  `work_triage` answer, and a person decides, as for `depends_on`.
- An item has at most 20 relations (`limit_reached`), an item cannot be related
  to itself (`cycle`), and a loop of relations is fine because nothing follows
  them.
- It needs the log raised to [format 18](upgrades.md#formats).

`work_next` does not prefer an item related to the one an agent just held:
that would need a rule for when the preference gives way to tier order, and it
is left out until there is one.

#### Card actions on My queue

These are the person's moves on a card in [My queue](#my-queue). Each is one
record, written with a person's token for the team the token belongs to, and
each is [format 10](upgrades.md#formats): until a person raises the log to 10
the calls are refused with `format`. A repeat, or a move that changes nothing,
is refused with `no_change`; a closed item with `closed`.

- **Retry** gives an item that stopped for want of tries a fresh set on the
  attempt it was working. The item must be held by nobody, with an open
  attempt that is not done and has used its tries; for anything else the call
  is `no_change`. A failed check is not retried here: it takes a note or a
  redo, as before.
- **Snooze** hides an item from My queue until `until_ms`, which must be after
  now and at most 30 days away (`bad_time` otherwise). The item must wait on a
  person. **Park** hides it with no end time, and **unpark** shows it again.
  Both leave the item's stage alone, so an agent can still claim what is
  claimable, and neither counts as the person acting on the wait: the time to
  first human action keeps running.
- A snooze or a park covers the wait it was set on. If the item later waits for
  a new reason (an answered question that then fails, a proposal accepted and
  then stopped), the wait is new and the item is back in My queue. An item
  restored from a snapshot, whose wait began earlier, stays hidden.
- **Unblock** marks one dependency resolved: `to` must be an item the item
  still waits on, and the link is dropped, as `unlink` drops it. It differs
  in that the log says the person resolved it, and a link that holds nothing
  is `no_change`.

#### Person tools over MCP

`kbl-mcp person` serves the actions above and My queue as MCP tools, so a
person can work the queue from their own MCP host. It is a separate process
from the agent server, started with a person's token:

```bash
KBL_PERSON_TOKEN=... KBL_TRACKER_URL=http://127.0.0.1:8080 \
  kbl-mcp person --team default
```

| Tool | Does |
|---|---|
| `my_queue` | `GET /v1/work/queue`, with an optional `limit` |
| `accept_proposal`, `reject_proposal` | Accept a proposal, with an optional `tier`, or reject it |
| `answer_question` | Answer the open question on an item with `chosen` or `text` |
| `set_tier`, `flag_item`, `unflag_item` | Change an item's priority, or flag it |
| `add_note` | A note, review comment or priority change, as `human_input` |
| `redo_from_decision` | `POST /v1/work/redo`: start a new attempt from a recorded decision; `note` is an `add_note` offset |
| `retry_item`, `snooze_item`, `park_item`, `unpark_item`, `unblock_item` | The [card actions](#card-actions-on-my-queue) |
| `block_item`, `lift_block`, `lift_resource` | [Block an item](#blocking-an-item) until a time or on a named resource, lift one block, or lift every block on one resource |
| `classify_item` | Set an item's type, area, size or needs: [Labels, milestone, type, area and size](#labels-milestone-type-area-and-size) |
| `relate_items`, `unrelate_items` | Relate two items, or remove the relation: [Related items](#related-items) |
| `request_review`, `request_changes`, `mark_merged`, `rate_summary` | The [review actions and summary marks](#review-actions-and-summary-marks) |
| `take_item`, `reassign_item`, `steer_agent` | [Assignees](#assignees): take an item, assign it to a person (`to`) or to nobody (no `to`), or send a note to the agent holding it |
| `close_item` | Close an item as `dismissed` or `completed` |
| `edit_proposal` | Edit a proposal's title or tier, or replace triage's `depends_on` and `split` (these need `proposal`, the offset of the answer you read) |
| `feature_status` | `POST /v1/work/features/get` with `feature`. The feature page as a person reads it, cut to a size a model can read: the current rulings (at most 40), the open proposals (20), the newest unresolved thread entries (20), the newest published commits (5) and `built`. `truncated` and `omitted` say what was left out. Recorded fields only; nothing is ranked |
| `feature_propose_ruling` | `POST /v1/work/features/rulings/propose` with `feature`, `title` and `text`. Suggests a ruling in your name. It needs the reviewer role, takes no `source` and commits nothing |

There is no person tool to commit, supersede, accept, reject or publish a ruling. Those are the dashboard and the
REST routes only, so a host model cannot decide for its person.

Every action the dashboard offers on a card is a REST route and a person tool.
Each takes a person's token only; an agent's token gets `403`.

| Action | REST route | Person tool | Dashboard |
|---|---|---|---|
| My queue | `GET /v1/work/queue` | `my_queue` | Needs you |
| Accept | `POST /v1/work/proposals/accept` | `accept_proposal` | yes |
| Reject | `POST /v1/work/proposals/reject` | `reject_proposal` | yes |
| Take back a policy acceptance | `POST /v1/work/proposals/undo-admission` | `undo_admission` | yes |
| Edit a proposal (title, tier, dependencies, split) | `POST /v1/work/proposals/edit` | `edit_proposal` | dependencies and split |
| Answer a question | `POST /v1/work/questions/answer` | `answer_question` | yes |
| Set tier | `POST /v1/work/tier` | `set_tier` | yes |
| Flag, unflag | `POST /v1/work/flag`, `/unflag` | `flag_item`, `unflag_item` | yes |
| Note, review comment, priority change | `POST /v1/work/note` | `add_note` | no |
| Steer an agent | `POST /v1/work/steer` | `steer_agent` | yes |
| Rate a summary | `POST /v1/work/rate-summary` | `rate_summary` | yes |
| Take, reassign | `POST /v1/work/take`, `/reassign` | `take_item`, `reassign_item` | yes |
| Retry | `POST /v1/work/retry` | `retry_item` | no |
| Have an agent fix a failed check | `POST /v1/work/fix-check` | none | yes |
| Snooze | `POST /v1/work/snooze` | `snooze_item` | no |
| Park, unpark | `POST /v1/work/park`, `/unpark` | `park_item`, `unpark_item` | no |
| Block, lift | `POST /v1/work/block`, `/lift-block` | `block_item`, `lift_block` | no |
| Unblock a dependency | `POST /v1/work/unblock` | `unblock_item` | no |
| Relate, unrelate | `POST /v1/work/relate`, `/unrelate` | `relate_items`, `unrelate_items` | no |
| Request review, request changes, mark merged | `POST /v1/work/request-review`, `/request-changes`, `/mark-merged` | `request_review`, `request_changes`, `mark_merged` | no |
| Close | `POST /v1/work/close` | `close_item` | yes |

A last column of `no` is an action the dashboard does not show yet; it is
reachable by REST and MCP. A tool of `none` is one only REST and the dashboard
have. Not in the table: `POST /v1/work/unlink`, a dependency edit with no tool (use `unblock_item`), reopening a root, which only
upstream sync writes, and the org-level writes (budgets, prices, rules).

Every write takes an optional `request_key`, as the REST calls do. A tool
refuses a parameter it does not list before it calls the tracker.

The token is held by this process alone. It is read from `KBL_PERSON_TOKEN`,
which the agent server never reads, and at start the server asks the tracker
whom the token belongs to. An agent's token is not a person's, so the server
exits and lists no tools. The tracker also refuses an agent's token on every
person route, and writes each record under the person's name with the actor
`person`, so a record made through MCP looks like one made in the dashboard.
`--team` (or `KBL_TEAM`) fixes the team; a token in more than one team needs
it, and a token not in that team does not start. Run the person server in the
person's own MCP host, not in an agent's: an agent that can run a command in
the same environment can read the token.

Add a tool by adding an entry to the table in `mcp/src/person/table.rs`, and a
row to the threat model.

#### Assignees

An item has at most one assignee, as in Linear or GitHub. Any person of the
team may set or clear it, and it stays through a close and a reopen. The three
moves are [format 12](upgrades.md#formats): until a person raises the log to 12
they are refused with `format`. Each needs an open, accepted item (`closed`,
`not_ready`), and a move that changes nothing is `no_change`.

- **Take** assigns the item to you. **Reassign** assigns it to a person of the
  team, or to nobody. The tracker refuses a person outside the team as
  `not_member`.
- A person assignee means you are doing it yourself, so no agent claims it.
  Where the item would be Ready it waits in Needs you as `taken` instead. Other
  reasons to wait (a question, a failed check, used tries, a flag) come first:
  they say what to do, the assignee says who. An item in review or blocked
  stays there.
- If an agent holds the item, it keeps the hold. When it finishes or releases,
  the item stops in Needs you as `taken` instead of going back to Ready. Stop
  it (`released`) to end the agent's work now. Reassigning to nobody returns the
  item to Ready.
- **Steer** sends a note to the agent holding the item: it names the attempt
  held and is refused without a holder (`not_held`) or for another attempt
  (`wrong_attempt`). The agent reads it as a note on its attempt, through the
  same read as any other note, and it counts as a note for redoing a red check.
- My queue is per person: an item assigned to a person is only in that
  person's queue. Unassigned items are in everyone's.
- A take, a reassign and a steer each count as a person acting on the wait for
  [time to first human action](#time-to-first-human-action). The wait a take
  starts is counted as acted on, since the person chose it.
- **An agent assignee** (`{"agent": "w1"}`, from [format 13](upgrades.md#formats))
  means only that agent works the item. It must be an agent of the team that
  is not revoked (`not_member`), and only a person sets it. The item stays
  Ready and shows in everyone's My queue when it waits on a person. Below
  format 13 it is refused as `bad_assignee`.

##### How the claim reaches the assigned agent

The fold refuses `claimed` by any other agent as `not_assignee`. A hold is
still one slot that a claim fills only from Ready, so assigning or reassigning
while an agent holds the item never makes a second holder: the holder keeps
it until it finishes, releases or lapses, and only then can the assignee claim.

The tracker does not publish an agent's item to a ready lane. When the
assignee calls `work_next`, the tracker claims its assigned Ready item in the highest-priority lane
straight from the state, ahead of the lanes, and nobody else is ever handed
it. A ready record published before the assignment is acked by whichever
agent polls it and is not published again, so:

- no agent gets the item back, and none passes it between them;
- the item spends none of Felix's handouts, which dead-letter a record at
  their limit: the record is acked, never nacked;
- the assignee is never starved, since nothing else can claim the item.

A direct claim has no Felix delivery. The agent extends it as usual and the
tracker's sweep lapses it when it is not extended.

A restarted tracker takes a direct claim back from the log without polling
Felix, whoever the item is assigned to by then. A `claimed` record from format
15 says whether it was direct (`direct: true`), which covers a claim made for a
filter or among several roots, where the item is assigned to nobody. A claim
from before then has no flag and counts as direct only when the item was
assigned to the claiming agent, since a lane claim is never written for an item
assigned to an agent. Until the format is raised the tracker writes no flag, so
an unassigned direct claim does not survive a restart. A lane poll that meets
the held item's old record before its agent has called again does not lapse the
hold either. The hold then runs one visibility period from the restart, past any
deadline the old tracker gave, and lapses unless the agent extends it. So a
restart neither ends a direct claim early, which would let a new holder start a
second attempt while the first still works, nor spends a handout on another
item's ready record looking for it.

If the assigned agent goes away (it is revoked, or makes no call to the
tracker to claim, extend or finish work for `KBL_ASSIGNEE_AWAY_SECS`, 600 by
default, counted from the tracker's start), the sweep writes
`reassigned` to nobody as the tracker, and the item goes to the whole team.
The story shows why. A busy agent working another item still extends it, so
it keeps its assigned items. A revoke drops the assignee at once only on the
tracker that served it; a restarted tracker waits out the away time.

Reassigning or clearing an agent while it holds the item leaves its hold in
place until it finishes, releases or lapses, across a tracker restart too.

#### Review actions and summary marks

A person's moves on an item's pull request, and on the summary an agent handed
off. Each is one record from a person's token, [format 11](upgrades.md#formats):
until a person raises the log to 11 the calls are refused with `format`. A move
that changes nothing is `no_change`.

`pr_status` is what upstream says and only ingest writes it. These records never
change it. They are what a person did, kept beside it on the item.

- **Request review** names who was asked (`reviewer`, up to 100 characters, no
  control characters). The pull request must be open upstream, reported by the
  item, and not already approved; a repeat of the same ask is `no_change`, and
  another reviewer replaces it. The tracker does not contact anyone: the ask is
  a note on the item, so it is for a person to make it on GitHub as well.
- **Request changes** records that a person sent the open pull request back.
  Same conditions as the ask, and it answers a standing ask. It does not start a
  redo: that is still a note or a redo, as before.
- Both go stale rather than wrong. Upstream showing a review (approved, or
  changes requested for an ask), the request no longer open, or the item
  reporting a different request drops them, so a later round starts clean.
  A new ask also drops the earlier send-back.
- **Mark merged** is for a merge the person saw that ingest has not recorded. It
  works when upstream has not reported the request, still shows it open, or
  already shows it merged, and closes the item as merged, as a `close` with
  `merged` does. It is refused as `no_change` when upstream shows the request
  closed without a merge, or the item reports no request. The tracker never
  merges.
- **Rate summary** marks the summary one attempt handed off: `attempt` must
  exist and be finished (`wrong_attempt`, `not_ready`). The latest mark for an
  attempt stands, and the same mark again is `no_change`. It works on a closed
  item too, since it judges what the agent wrote. It is not an action on the
  wait, so time to first human action keeps running. The mark shows in the
  story section of the panel; nothing computes a trust number from it yet.

### One agent token per session

Two `kbl-mcp` sessions that share a token claim as one agent, so give each
session its own. With teams on (`KBL_ORG_NAMESPACE=kbl`), an org admin adds
an agent with one command, and its token works on the next call, with no
restart:

```bash
export KBL_TRACKER_TOKEN=<an org admin's token from the token file>
kbl-tool agent add w2 > w2.token      # prints the token once; keep it like a password
kbl-tool agent add w3 > w3.token
kbl-tool agent add w4 > w4.token
kbl-tool agent list                   # each agent and what it holds
kbl-tool agent revoke w3              # its next call gets 401; its holds are released
```

Start each `kbl-mcp` session with one of those tokens as its
`KBL_TRACKER_TOKEN`. The agent works in `KBL_NAMESPACE`'s team unless
`--team` names another.

- The tracker makes the token from 32 random bytes and answers it once. Only
  its SHA-256 is kept, on `org.events` as `agent_added`, so a lost token
  cannot be shown again: revoke the agent and add another.
- A name is used once per team. A name already in the token file, or ever
  added before, revoked or not, is refused with `name_taken`, so a new token
  never takes over an old agent's holds or records.
- Revoking writes `agent_revoked` and the token stops working. Every item the
  agent holds is then released with the reason `revoked`, the way the sweep
  releases a lapsed claim, and the item is ready for another agent.
  Running the revoke again writes nothing and releases anything still held.
- Agents in the token file keep working as before. They cannot be revoked
  with the command: remove them from the file and restart the tracker. The
  tracker will not start while the token file names an agent `agent add`
  minted and nobody revoked.
- A team has at most 256 live agents. Revoking one frees its place.
- While the tracker does not hold the org lease, a token the token file does
  not name gets `503` with `org_unavailable`: another tracker may have revoked
  it. It serves again once it has the lease back and has reread `org.events`.
- Without teams on, the agent routes answer `404` with `teams_off`.

### Waiting on workflow runs

Some work is done except for evidence that takes hours, such as a model-checking
run or a simulation sweep. The agent finishes with `work_complete` and names the
runs in `runs`: at most 8 GitHub Actions run links in the item's repo, each with
an optional note, `wants`, on what a pass shows. The attempt is over and the
agent is free. The item is Blocked until every run succeeds. Then it moves on
as if it had just finished: a fix goes to In review and may be merged by its
lane, and other work is done. Until then nothing marks it ready to merge.

`kbl-ingest` reads each waited-on run on every poll and writes `run_ended` with
the conclusion, the commit the run was on and, for a failure, the failing jobs
and the end of the first one's log. It reads only runs in a repo it is set up
for, with the `actions: read` permission. There is no webhook for this.

Only the conclusion `success` passes. `wants` is for people: the tracker runs no
model, so the workflow has to fail when what it names does not hold. The run's
commit is recorded and shown, not compared with the pull request's head, so a
reviewer checks that the run was on the right code.

A run that ends any other way opens a `fix_check` item under the waiting one,
paid from the root's budget, with the failing jobs in context `run-failure`. The
waiting item stays Blocked while that item is open and then goes to In review.
A fix for a failed run may itself finish with `runs`. Up to `auto_fix_tries`
fixes follow one another; past that, when the budget cannot pay, or when the run
is not found, the item goes to Needs you. An item with a failed run is never
merged by its lane: a person merges it. A redo or a reopen drops the wait.

This needs log format 65, and a root imported from GitHub.

### Running the ingest worker

To set ingest up for the first time, start with [Setting up ingest](ingest-setup.md): `kbl-tool source init` writes a config and `kbl-ingest check` tests it, writing nothing.

`kbl-ingest` is a separate binary. It never writes to Felix: it reads
GitHub, then writes through the three `ingest` calls above under its own token,
and it makes no model calls. `kbl-ingest --config ingest.json` polls every
`poll_seconds` (default 300, a minimum of 60: the gap stretches when the request
budget needs it; see [Request budget](ingest-setup.md#request-budget));
`--once` polls once. `--webhook-listen` adds an
endpoint whose only effect is to wake the poll (a `check_suite`,
`pull_request` or `pull_request_review` event makes the next poll read the
pull request states at once): it checks `X-Hub-Signature-256`
against the secret named by `--webhook-secret-env`, and a `transferred` or
`deleted` event also forces a reconcile. An empty secret is refused, a repeated
`X-GitHub-Delivery` id is dropped, and wakes are at least
`--webhook-min-gap-seconds` apart (default 10). The endpoint serves plain
HTTP and a delivery carries the issue's text, so, like the tracker, it listens
only on loopback unless `--webhook-behind-tls-proxy`
(`KBL_INGEST_WEBHOOK_BEHIND_TLS_PROXY=true`) says a TLS proxy is in front.
GitHub reaches it through that proxy, which can forward to loopback without
the flag.

The ingest token can act only on roots ingest imported. A pull request an agent
reports is written to (made a draft) only when it is in the same repository as
the upstream issue, and that repository is one a rule names. A root a person
dismissed stays closed when its issue is reopened. Whether a close was
ingest's is read from the log (`GET /v1/ingest/roots`), not from saved state, so
a poll that stopped between the close and its save does not lose it. The same
goes for a reopen: an open root whose issue is closed stays open only when a
person reopened it. When ingest imported or reopened it and the issue closed
before a save landed, the next poll closes the root.
A close whose save was lost, with the issue open again by the next poll, is
undone the same way, unless the close was the merge of the item's pull request
(`closed_by_merge`). An imported root is saved as tracked only after its context
and admission are written, so a poll that fails partway resumes them.

Feature spaces add two reads and one write to each poll, for the open features whose repo a rule names
([Feature spaces](#feature-spaces)): the spec file at each published commit that has no copy yet, the comments of
the feature's upstream issue, and one comment on that issue for each committed ruling. The reads need contents and
collaborator permissions on the repo. The write needs issues: write on it, which is a new requirement of its own
and not covered by `open_prerequisites`; without it the comment is refused and shows as a failed write-back on the
feature (below). A source that cannot read them (Jira, Azure DevOps, GitLab) proposes and copies nothing, and one that
cannot comment records its write-backs as failed. The marker on GitHub is the `rocket` reaction, added by an account with `admin` or `write` access; a
reaction from anyone else counts for nothing. What it already did is read back from the
feature, so a lost state or a second worker repeats nothing. Ingest reads at most 50 features a poll and keeps only the
last one it read, so the next poll goes on after it and wraps: with more than 50 open features each is read within
ceil(n / 50) polls. Comments already proposed cost no request, a login's access is asked once a poll, and a thread
reads at most 500 unproposed rocketed comments and keeps 20 confirmed ones.

The write-back for a ruling is queued by the fold when the ruling is committed, on a feature that has an upstream
issue. Ingest posts one comment on that issue, "Decision committed by *person*: D4", with the committed title and
text copied inside a code fence, the feature id and a hidden mark naming the feature and ruling as its last line.
Before it posts, ingest lists the issue's comments and looks for one of its own logins that ends with the mark, so a
post whose answer was lost, a crash between the post and its record, a restart and a second worker all find the
comment and record it instead of posting again. Then `writeback_posted` records its link and the queue entry is done.
A superseding ruling gets its own comment, which says what it supersedes; earlier comments are never edited or
deleted. A poll posts at most 3 comments for a feature, 5 in a repo and 20 in all, counted when a post is tried, so a
tracker that refuses the record cannot raise them; the first refused record ends the comments for that poll. A
refusal (the issue is gone or locked, the credential may not comment, or the source cannot comment) is recorded as
`writeback_failed` at once, any other error is retried after 2, 4 and 8 polls, counted in polls whether or not the
feature is read in each, and then recorded failed. A ruling that is waiting does not use one of the feature's 3
comments. A rate limit or a closed fence does not count as a try: GitHub's rate limits include a 403 with a
`retry-after` or `x-ratelimit-remaining: 0`, or whose message names a rate limit or abuse detection, and other 403s
are refusals. With a GitHub App, ingest takes the App's own login (`<slug>[bot]`) from GitHub when `own_logins` is
unset. If ingest still has no own login it posts nothing and the write-back shows as failed, and `kbl-ingest check`
reports an error. A failed write-back stays on the feature with its reason, leaves the queue and does not touch the
light; the feature's owner or an admin puts it back with `POST /v1/work/features/rulings/writeback/retry`, up to 5
times for a ruling. Our own comment is never proposed back.

A comment `/decide <proposal> <digest>` on a feature's issue commits that proposal when the commenting account (its numeric id) maps to a
person who may decide the feature at that moment. To map a login, call `POST /v1/work/logins {login}` as the person. It answers
once with a code. Post `/kbl-link <code>` from that login on one of the feature's issues and the next poll maps it.
The digest is the `decide_digest` of the proposal on `POST /v1/work/features/get`. Only the first line of a comment is
read, a comment that was edited never counts, and a refusal shows on the feature with its reason and the login. A command from an account nobody mapped is dropped
without a note. Only refusals count toward a daily cap (10 per account, 200 per feature), never a commit, and no
lifetime total closes a feature. A command a cap or an outage holds back is not lost: ingest keeps its place by comment
id and asks again each poll until the command is committed or noted.
It needs the org log, since the grant is read from it. See
[the design](design/feature-spaces.md#upstream) for what is checked.

Ingest's saved state keeps an entry for each open issue, each transferred
issue, and each closed issue still waiting on its pull request. An issue that is closed
and settled (its root is closed, and a dropped issue's pull request has been
dealt with) is forgotten, so the state does not grow toward the 4 MiB limit.
Reopening such an issue still reopens its root, because the root says whether
ingest closed it.

```json
{
  "tracker": { "url": "http://127.0.0.1:8790", "token_env": "KBL_INGEST_TOKEN" },
  "github": { "token_file": "/run/secrets/github-token", "own_logins": ["kbl[bot]"] },
  "rules": [
    {
      "name": "agent-ok", "repo": "GetFelix/felix", "mode": "admit",
      "labels_all": ["agent-ok"], "labels_excluded": ["wontfix"],
      "priority_labels": { "p0": 0, "p1": 1 }, "default_tier": 2, "cap": 5
    }
  ]
}
```

A rule's `repo`, `labels_all`, `labels_any`, `labels_excluded`, `milestone`,
`assignee` and `type` are ANDed; `mode` is `admit` or `propose`; `triage` is `run` (the default) or `skip`, which with `admit` imports a root with no triage or augment item; `deploy_environments` (GitHub only) names the deployment environments watched for the repo's merged roots ([deploys](#running-the-ingest-worker)); `outside_authors` (GitHub only) is unset, which only proposes an issue whose author cannot write to the repo, or `admit`, which treats every author alike ([outside authors](#outside-authors)); `cap` limits
open roots; `target_repo` names where agents work (default: the issue's repo).
The first rule that matches takes the issue.

The GitHub credential is one of three, and the first one set is used:

1. `token_file`: a file holding a token, read again for every request, so a
   token refreshed beside the worker is picked up.
2. `app`: ingest mints installation tokens itself.
3. `token_env`: the environment variable holding a token.

```json
"github": {
  "app": { "id": 123456, "installation_id": 7890123, "private_key_file": "/run/secrets/kbl-app.pem" },
  "own_logins": ["kbl[bot]"]
}
```

`app.id` is the App's id (or client id). Name the installation with exactly one
of `installation_id`, `installation_repo` (`owner/name`) or `installation_org`;
the last two ask GitHub which installation serves that repo or organization,
and remember the answer. If GitHub then refuses that installation (404 or 401)
because the App was uninstalled and installed again, ingest asks once more and
fails with an error if the new answer is refused too; a fixed `installation_id`
is never looked up again. `private_key_file` must be mode 600 or 400, like the tracker's token file;
ingest refuses to start otherwise. A GitHub `api` that is not https logs a
warning, and so does setting more than one credential (the first in the list
above wins). `private_key_file` is the PEM GitHub gives out when the key is generated
(`RSA PRIVATE KEY` or `PRIVATE KEY`). Ingest signs a JWT with it (RS256, issued
60 seconds in the past, valid under ten minutes), trades it at
`POST /app/installations/{id}/access_tokens` and keeps the token until five
minutes of its hour are left, and reuses a token minted in the last minute
whatever the local clock says, so a fast clock does not mint on every request. A request GitHub answers with 401 mints a new
token and is sent once more; a second 401 stops the request with an error that
names the App id, never the credential. The key, the JWT and the token are never
logged, and an error from GitHub is passed through the secret redactor first.
The token stays in memory.

Each token asks for no more than ingest uses: Contents, Checks, Commit statuses,
Administration, Members and Metadata read, and Issues, Pull requests and Actions
write, each no higher than the installation grants and none it lacks. So the
Contents write that [saving an artifact as a pull
request](design/spec-editor.md#saving-as-a-pull-request) adds to the App is
never in ingest's tokens. Ingest learns the grant from the installation lookup,
or with one `GET /app/installations/{id}` for a fixed `installation_id`; when
GitHub will not say, it logs that and asks for the whole grant.

`open_prerequisites: true` on a rule lets ingest open issues in that rule's
`repo` for prerequisites, as in
[Prerequisites become upstream issues](#prerequisites-become-upstream-issues).
The credential then needs issues: write on that repo, on top of the read
access every rule needs. Leave it off and ingest sends no such request.

What it does with GitHub:

- **Cursor.** Each repo has its own cursor. Issues and comments are listed
  `since` that repo's cursor, oldest first. Re-listing is safe, because each
  step is idempotent: an issue listed again, or listed after ingest lost its
  saved state, is imported once (`dev/check-tracker-ingest.mjs` runs this
  against the dev stack). A repo that answers 403 or 404 (removed, renamed, or the
  App lost access) keeps its cursor and stalls only itself: the tracker gets a
  `source_stalled` record, shown in Needs you for that source, and a second
  record when the repo can be read again. State saved with the older single
  cursor is read once: every repo starts from it. The saved state also keeps a
  digest of each rule's selector (repo or project, labels, milestone, assignee,
  type, query). A rule that is new or whose selector changed drops its repo's
  cursor, so the next poll reads that repo in full, once, within the rule's cap;
  repos whose rules did not change keep their cursors. State saved before the
  digests existed reads as unchanged, so an upgrade re-reads nothing. This holds
  for GitHub, Jira, Azure DevOps and GitLab, which all keep one cursor per repo
  or project. A single-page
  listing is requested with `If-None-Match`, so an unchanged repo costs no rate
  limit. A spent budget or `retry-after` makes every later call wait.
- **Import once.** The item id is derived from the upstream id, and the fold
  refuses a second `imported` for it. A poll that stops before it saves finds
  its root again on the next poll and adds nothing.
- **Admit** writes `imported`, context for the issue text and the rule, and a triage and an augment item. The root stays in Triage, so no agent is handed its fix until its triage is accepted by a person or by a [triage policy](#accepting-routine-triage-by-policy); an accept takes the tier a person picks, else triage's, else the intake rule's (`intake_tier`). With `"triage": "skip"` it writes the `accepted` (carrying the rule's name as `triage_skipped`) and no items, so the root is Ready to fix at once. **Propose**
  writes `imported` and the context, and leaves the root in Triage. With a [triage policy](#accepting-routine-triage-by-policy) the tracker accepts an admitted root itself once its triage matches a rule.
- **Outside authors.** On GitHub, before either mode, ingest reads the
  author's permission on the repo. An author without write or admin, or one
  GitHub gives no answer for, is outside: the issue is imported with
  `outside`, only proposed whatever the rule's mode, and its intake note says
  why. A failed read stops the poll, so nothing is imported unmarked
  ([outside authors](#outside-authors)).
- **Cap.** A match over its rule's cap is not imported and is looked at again
  on later polls, oldest first, as roots close.
- **Comments** become `context` entries (`gh-c<id>`) that name the author.
  Comments by ingest's own logins are skipped, and an edited comment replaces
  its entry. Comments made while an issue waited over its rule's cap are read
  from the issue when it is admitted.
- **Transfers and deletions** show in no listing, so each open imported issue
  is fetched once every `reconcile_hours` (default 24). Each poll fetches its
  share, about `poll_seconds / (reconcile_hours * 3600)` of them, in key order
  after the last one read, and a webhook that names a transfer or deletion
  fetches everything at once. A redirect is a move
  (`context` entry `moved`, new id, same item); a missing issue is dropped.
- **Dropped with an open pull request.** After `closed` (dropped), the worker
  makes the pull request in the item's `pr` a draft and comments on it, once.
  It is the only write to GitHub.
- **Pull request state.** Each poll reads the pull request in an open root's
  `pr`, and writes a `pr_status` record when its phase, reviews or checks
  changed. The agent names the request, so it is read only if all of these
  hold: it is in the issue's repo and a rule names that repo; one of
  `own_logins` opened it; it was created after the item's first claim; and it
  is tied to the item, either by a closing reference to the issue in its body
  (`Fixes #812`) or by its head branch, which is `kbl/<item id>`. The claim
  reply gives the agent that name as `item.pr_branch`. The branch the agent
  reported in `work_progress` is not a link, and the tracker refuses a `pr`
  that another open item already reports (`pr_in_use`), in any letter case:
  `getfelix/felix#12` and `GetFelix/felix#12` are one request, and the
  tracker records the casing already in use.
  Reviews count only from the repo's owners, members and collaborators, the
  latest per reviewer; a dismissed review no longer counts. Every page of
  reviews is read. If GitHub refuses a page, or there are 2,000 reviews or more, the
  request reads as not reviewed (or as waiting on the reviewers asked), never
  as approved from part of the list. Checks are the
  check runs and the commit statuses on the head commit, with statuses paged
  so none are lost; a status written by one of `own_logins`, or a check run
  written by an App whose `<slug>[bot]` login is in `own_logins`, is ignored
  (so a required check must come from another App, such as GitHub Actions). When
  the credential may read which checks the base branch requires, only those
  count, and a required one with no result yet is pending. They are the
  checks its branch protection requires together with the ones its rulesets
  require, each asked once a poll. When neither can be read, or none is
  required, every check counts. A protection that exists but cannot be read
  (it takes admin rights) adds nothing to what the rulesets name. A listing that failed or was cut
  short is pending, never green and never "no checks"; a red result is kept.
  A merge counts only into the repo's default branch and by someone other
  than `own_logins` (agents never merge their own work, a person does), and
  then closes the root as merged (`closed` with reason merged, which the
  ingest token may write only for a merged status of the item's own request).
- **Known flaky checks.** A red check whose name and failure text match an
  entry on the flake list ([below](#known-flaky-checks)) is re-run once
  before it becomes work. The worker asks GitHub to re-run the failed jobs of
  the check's workflow run and records the request as pending, not red, so
  the item never goes to Needs you for it. When the re-run is green it
  writes `flake_retried` (`passed: true`) and the item shows it; when the
  check fails again it writes `flake_retried` (`passed: false`) and records
  the red as usual. One re-run per commit: a push, or a check that is not
  an Actions job (a commit status, another App), is never re-run. A check run
  as cancelled is not a failure. While a re-run is out the whole check status
  is recorded as pending, so another check going red on the same commit is
  not shown until the re-run settles or the wait runs out. If GitHub refuses (no `actions: write`, a run
  too old to re-run) or the old failure is still shown after 10 polls, the red
  is recorded as it would be without the list.
- **Failed checks.** A red that stays red is reported as `check_failed` with
  the end of the job's log, once per request, check and head commit, and may
  become `fix_check` work ([below](#failed-checks-become-fix-work)). Reading
  an Actions job's log needs Actions: read.
- **Conflicts.** The pull request's `mergeable` goes on `pr_status` from
  format 29, which can open `update_branch` work, and a red on a head that was
  green before the base moved is reported as a `semantic_conflict`
  ([below](#a-stalled-pull-request-becomes-update-work)).
- **Default branch.** Each poll reads the checks on every followed repo's
  default branch head and reports `main_status` when it turns red or green,
  which can open `fix_main` work ([below](#a-red-default-branch-becomes-fix-work)).
- **Releases.** A merged root that an open item's link waits on for a release
  (`awaits_release` in `GET /v1/ingest/roots`) gets a `shipped` record once a
  published release carries its merge commit. The worker records the oldest
  stable release after the merge that contains it: drafts and prereleases are
  ignored. It lists the repo's releases newest first, at most 5 pages of 100.
  GitHub orders that list by creation time, so a draft published long after it
  was made can sit further down; the worker reads one more page past the first
  release published before the merge to catch those, then stops. If the 5
  pages run out before it sees a release older than the merge, it records
  nothing for that root, never a release that may be later than the right one,
  and says so in its log: a person records `shipped` for it. It then compares
  the merge commit with each tag, oldest first (`ahead` or `identical` means
  the tag contains it). One poll makes at most `release_compares_per_poll`
  requests in this step, pull request reads and compares together (default
  20), and a tag found not to contain the merge is not compared again, so the
  search carries on over later polls. A request GitHub answers 404 or 410 for
  is read again on a later poll. A root whose compare fails, whose `shipped`
  is refused, or whose merge is past the page bound sits out the next 10 polls,
  so it cannot spend every poll's budget. This step runs last in a poll, after
  the cursors move, so a rate limit here holds up nothing else and the tags
  already found not to contain the merge are kept. A request merged without a merge time, or by one
  of `own_logins`, ships nothing. It checks only a request it may read under
  the rules above. The token needs read access to the repo's contents for the
  compare call and the release list. A merged root nothing waits on costs no
  requests. A tag that is later moved or deleted is not looked at again, and a
  fix that reaches a release only by a cherry-pick is never found: a person
  records `shipped` for those.
- **Deploys.** From format 53 the worker watches each repo's 50 most recently
  merged roots whose request it followed to the merge. Each poll it lists the
  repo's deployments (one page of 100, newest first) and, for each of up to 8
  environments, takes the newest deployment whose latest status is `success`
  as what that environment runs, reading at most 3 deployments' statuses per
  environment. Environments marked transient (GitHub's per-pull-request
  previews) are never watched, and of the rest production environments come
  first, then the most recently deployed, up to the cap. A rule's
  `deploy_environments`, a list of up to 8 environment names, watches only
  those; when several rules name the same repo, every one of them must set it,
  and the lists are joined. An environment whose newest deployment has the
  same id as last poll, and a final status, is not read again.
  When an environment's live commit has changed since the last
  look, it compares the root's merge commit with it: `ahead` or `identical`
  writes `deployed` for that environment, and a live commit that `behind` or
  `diverged` says is without the merge writes `rolled_back` where the root's
  entry for that environment was live. A compare GitHub answers 404 for (a
  commit or branch it no longer has) writes nothing and is tried again on a
  later poll. A commit already compared is not compared again. It also lists
  the repo's recently closed pull requests (one page of 100, the most
  recently updated) while any watched root is unreverted, and writes
  `reverted` when a request merged into the default branch has a line that is
  exactly `Reverts owner/repo#N` or `Reverts #N` (a final period is allowed)
  naming the root's request, the body GitHub's Revert button writes. A
  request whose body has a line `This reverts commit <sha>.` with the full
  40-digit hash, which `git revert` writes, is read too: ingest asks GitHub
  which merged request into the default branch brought that commit in
  (`/commits/<sha>/pulls`, at most 5 lookups a read) and marks that root.
  Every such line counts, so a batch revert marks each root, and a line
  inside a fenced code block does not. Only one page is read, so a revert merged while
  ingest was down for a long time, or on a repo so busy that 100 other pull
  requests were updated since, is not seen: a person or an agent records it
  with `reverted`. A record the log refuses (a log below format 53) is not
  asked for again. One poll makes at most
  `deploy_reads_per_poll` requests in this step (default 20), including those
  of a failed read; the repo the step starts with changes every poll, so the
  rest are served in turn. Deployments made without the Deployments API (a
  push to a host that never reports back), and a revert written by hand
  without that line, are not seen: a person or an agent records those with the
  same records. The token needs read access to deployments.
- **Links.** Blocked-by and sub-issues become `linked` edges once both issues
  are imported, in the same repo or another one the rules import. A link to
  an issue no rule imports waits until one does. When a dependency is removed
  upstream, ingest writes `unlinked`, and an item that waited only on it
  leaves Blocked. Ingest removes only an edge its own `linked` created. It
  never removes an edge that was there before its link: one from an agent's
  prerequisite (with its release wait), from an answer that moves the work
  elsewhere, or one a person or an agent linked. The tracker refuses ingest's
  `linked` of such an edge as `already_linked`, and its `unlinked` as
  `not_ingests`. A person who links an edge ingest made makes it theirs too,
  and so does an agent's prerequisite that names it. Ingest does not retry a
  link refused as `already_linked` until upstream drops the dependency or the
  next reconcile.
  An agent's `work_link` of an edge that is already there is refused as
  `already_linked` and not logged, so the edge stays ingest's and goes when
  upstream drops it; the agent can link it again after that. Nothing is
  unlinked from a listing that may be incomplete: a failed or rate-limited
  read, a list with a second page, a redirect or 410 for a transferred issue,
  404 on both lists, or an entry without a number. A 404 on one list while
  the other answers means that list is not offered for the repo, and it
  counts as empty. A dependency that was transferred keeps its edge: it is
  listed under its new id, and if ingest has not seen the move yet it reads
  the old id first and leaves a redirected one alone. One in a repo ingest
  cannot read at the moment is left alone, since GitHub may just be hiding it.

An issue that leaves its rule and later matches it again gets a
`returned_to_scope` record, and the item leaves Needs you for the stage it had.
A person can write the same record to keep an item whose issue no longer
matches. `returned_to_scope` is the first record of format 2, so the tracker
refuses it until a person raises the log to format 2 (see
[upgrades](upgrades.md#upgrade)). Until then a returning item stays in Needs
you, as before, and ingest writes the record at its next reconcile after the
raise, or sooner if the issue changes. Ingest brings back only items it took
out: a `left_scope` a person wrote stays until a person clears it.

An issue is held to the rule that imported it. Renaming or removing that rule
in the config takes its items out of scope. One case has no rule: an issue
reopened after ingest forgot it, while no rule matched it. The first rule that
matches it later becomes its rule, if that rule is under its cap.

### Grants

| Principal | May do |
|---|---|
| The tracker | The only publisher of `work.events` and `work.ready.*`, and the only writer of item and budget keys |
| An agent | Call the tracker with its own token, for claims and everything else. Read items and the stream. No access to `work.ready.*` |
| A person | Use the dashboard and REST. Their actions reach `work.events` through the tracker |
| The viewer | Read only |

With [teams](#teams), each row holds per team: the tracker publishes to a team's streams only through a Felix token narrowed to that team's namespace, and a viewer reads only the teams they belong to.

### Teams

Partly built: the `org.events` records and fold exist in `kbl-core`. The tracker keeps a team table and serves the `/v1/teams/{team}/` paths and `GET /v1/me`. With `KBL_ORG_NAMESPACE` set it reads `org.events`, and `POST /v1/org/teams` (with `kbl-tool team create`) adds a team while it runs. Agents can be added and revoked on `org.events` ([One agent token per session](#one-agent-token-per-session)). Members are added with `member add` ([Roles inside a team](design.md#roles-inside-a-team)); every person route checks their role. Ingest tokens and grants are not on `org.events` yet: the token file's people are the org admins, and its agents and ingest workers belong to `KBL_NAMESPACE`. This is the sketch for [Teams in design.md](design.md#teams)
([#185](https://github.com/GetFelix/KBL/issues/185)). One tracker serves
several teams, each in its own Felix namespace with its own `work.events`.

**Settings.** One new setting turns teams on. Without it the tracker runs as
it does today.

| Variable | Default | What |
|---|---|---|
| `KBL_ORG_NAMESPACE` | unset | The namespace that holds `org.events`, and it must be `kbl`. Set, the tracker serves every team the org log lists. Built |
| `KBL_NAMESPACE` | `default` | The first team. With teams on, it is adopted as a team the first time the tracker finds `org.events` empty |
| `KBL_TRACKER_TOKENS_FILE` | required today, optional with teams | Read as today. Its entries belong to the first team, and its people are org admins |
| `KBL_TEAM_INFLIGHT` | 64 | Calls in flight per team, so one busy team cannot starve the others. Built |

Teams, people, roles, agents, sources, ingest workers and grants come from
`org.events`, not from a file, so they change without a restart. Each holds a
token's SHA-256, never the token. A record on `org.events` looks like this:

```json
{"kind": "agent_added", "team": "payments", "agent": "w1",
 "token_sha256": "<hex>", "by": "ana", "at_ms": 1762900000000}
```

**Which team a call is for.** An agent or ingest token is bound to one team,
so its calls go to that team and `kbl-mcp` and `kbl-ingest` need no change.
A person can be in several teams, so person calls name the team in the path:

| Path | Team |
|---|---|
| `/v1/teams/{team}/work/...` | `{team}`. Every route under `/v1/work/` and `/v1/ingest/` has this form too |
| `/v1/work/...`, `/v1/ingest/...` | The token's team. A person in more than one team gets `400` with `why: team_required` |

A team the caller does not belong to answers `404` with `why: unknown_team`,
the same as a team that does not exist. An agent or ingest token used with
another team's path gets the same answer.

**Org and team routes.** All take a person token. The tracker checks the
role, appends to `org.events` if the org fold accepts the record, and answers
with the record's offset.

| Call | Role | Records |
|---|---|---|
| `GET /v1/me` | Any person | Nothing. Answers the person's teams and role in each |
| `GET /v1/org/teams` | `org_admin` | Nothing. Every team, whether it was adopted, and whether it is serving. Also `org_writable`, see below. Built |
| `POST /v1/org/teams` `{team, display_name?}` | `org_admin` | `team_created`. The tracker then creates the team's streams and group if they are missing, takes its lease and serves it. Answers `{team, created, offset, serving}`; a team already on the log answers `created: false`. Built |
| `POST /v1/teams/{team}/members` `{person, role, repos?}` | Team `admin`, `org_admin`. Built | `person_added` for a new person, with a new token answered once; then `role_granted`. `role` is `viewer`, `reviewer`, `triager` or `admin`, and `repos` narrows it to some of the team's sources (not `admin`). Answers `{changed, offset, token?}`. `409` with `why: unknown_source` or `role_scope` as the log refuses |
| `DELETE /v1/teams/{team}/members/{person}` | Team `admin`, `org_admin`. Built | `role_revoked`. The last admin of a team stays |
| `POST /v1/teams/{team}/members` `{person, role: "decider", repos?}` | Team `admin`, `org_admin`. Built for `decider` only | `role_granted` with role `decider` for a person who is already a member, with `repos` as sources the team owns. Answers `{changed, offset}`. `409` with `why: format` until the org is at format 4, `not_member`, `unknown_person` or `unknown_source` as the log refuses. Any other `role` is `400` `role_not_supported` |
| `DELETE /v1/teams/{team}/members/{person}/decider` | Team `admin`, `org_admin`. Built | `role_revoked` with role `decider`. The member keeps their role. Answers `{changed, offset}` |
| `POST /v1/teams/{team}/agents` `{agent}` | `org_admin` today; team `triager` once roles exist | `agent_added`, with a new token answered once: `{team, agent, token, offset}`. Built |
| `GET /v1/teams/{team}/agents` | `org_admin` today; team `viewer` once roles exist | Nothing. Names, who added each, whether each is revoked, and what each holds. Token-file agents are listed with `token_file: true`; one whose name was revoked while minted carries `revoked_minted: true` instead of a second row. Built |
| `DELETE /v1/teams/{team}/agents/{agent}` | `org_admin` today; whoever added it, or team `admin`, once roles exist | `agent_revoked`, then a `released` with the reason `revoked` on the team's log for each hold. Answers `{revoked, released, offset}`. Built |
| `POST /v1/teams/{team}/sources` `{source, repo}` | Team `admin` | `source_added`. `409` with `why: source_owned` when another team owns it |
| `POST /v1/teams/{team}/ingest` `{name}` | Team `admin`, `org_admin` | `ingest_added`, with a new token answered once: `{team, name, token, offset}`. `409` with `why: name_taken` when the token file or the log has the name. `kbl-tool ingest add <name> --team` calls it. Built |
| `POST /v1/teams/{team}/grants` `{from_team, agents?, repos?, max_pending?}` | Team `admin` of the receiving team | `grant_added`: agents of `from_team` may file prerequisites here |
| `DELETE /v1/teams/{team}/grants/{from_team}` | Team `admin` | `grant_removed`. Proposals already filed stay |
| `GET /v1/teams/{team}/connections?limit=&after=` | Any person of the team | Nothing. A page of the team's connections (50 by default, at most 200, `next` names the cursor): vendor, group, pool, secret reference and version, never a secret, and how many sources each serves and runs. Built |
| `POST /v1/teams/{team}/connections` `{name, vendor, group, pool, secret}` | Team `admin` | `connection_set`. `secret` is `none` or `file:<name>`, a file the worker's `allowed_secrets` must list. Sources already connected through it are kept. Built |
| `DELETE /v1/teams/{team}/connections/{name}` | Team `admin` | `connection_removed`, refused with `connection_in_use` while it serves sources. Built |
| `POST /v1/teams/{team}/connections/{name}/rotate` | `org_admin` | `connection_rotated` with the next secret version. Built |
| `PUT /v1/teams/{team}/connections/{name}/secret` `{envelope, app?, expires?}` | `org_admin` | Takes a secret sealed in the browser to exactly the group's active keys; `expires` is `YYYY-MM-DD`. Built |
| `GET`, `POST /v1/teams/{team}/worker-keys/{group}`, `DELETE .../{id}?force=true` | Any person to list, `org_admin` to change | The group's worker keys, each with the connections it could read. `force` retires a lost or leaked key and marks those connections for rotation. Built |
| `GET`, `PUT /v1/ingest/secrets/{name}` | Ingest | Reads the sealed secret; re-seals it to the group's keys, from a worker that proves it holds one. Built |
| `GET /v1/teams/{team}/sources?limit=&after=`, `GET /v1/teams/{team}/sources/{source}` | Any person of the team | Nothing. A page of connected sources with connection, level and paused; one source with its rules as saved and as its worker reads them (`effective`). A source id holds `:` and `/`, so percent-encode it in the path. Built |
| `POST /v1/teams/{team}/sources` `{connection, sources: [{source, level?, template?, overrides?, rules?}]}` | `org_admin` (no person proof yet) | `sources_connected`: 1 to 100 sources, saved paused. Each rule's `repo` is the source's own or left out; a template's rules name none. `400` `bad_rules` with the problem in `error` when a rule fails the same checks ingest runs. Built |
| `PUT /v1/teams/{team}/sources/{source}/rules` `{template?, overrides?, rules?}` | Team `admin` | `rules_set`, checked the same way. Built |
| `GET /v1/teams/{team}/rule-templates`, `PUT /v1/teams/{team}/rule-templates/{name}` `{rules}` | Any person; team `admin` to write | `rules_template_set`. Refused when a rule names a `repo`, or a source using the template would no longer pass. Built |
| `POST /v1/teams/{team}/sources/pause`, `/resume`, `/remove` `{sources}` | Team `admin` | `source_paused`, `source_resumed`, `source_removed` for 1 to 100 of the team's sources. Built |
| `POST /v1/teams/{team}/sources/{source}/check` `{draft?}` | Team `admin` | Nothing on the log. Queues a check of the source's saved rules, or of `draft` (`{template?, overrides?, rules?}`, checked as `rules_set` would be), for the worker serving it; answers `202` with `id`. At most 8 wait per team (`429` `too_many_checks`), each for 10 minutes. Built |
| `GET /v1/teams/{team}/sources/{source}/check/{id}` | Any person of the team | Nothing. `state` (`pending` or `done`), `report` once the worker wrote it (`ok`, `findings`, and per rule a sample of what it would import with totals), and `expires_ms`; a report is kept an hour. Built |

The source records need org format 3 (`format_raised` through `POST /v1/org/records`). Every rule field ingest reads in `ingest.json` is accepted, for every vendor: labels, milestones, JQL and components for Jira, saved queries and area paths for Azure DevOps, and so on. The checks live in `kbl-core` (`intake::resolve_rules`), so the dashboard can run the same ones. `POST /sources` and `POST /sources/resume` answer `409` with `config_conflict` while a worker of the team still reads rules from its `ingest.json` (it said so within the last hour), so the file and the tracker never both steer a team. Ingest records about another team's source, or a source this team removed, are refused with `source_closed`.

`org_writable` on `GET /v1/org/teams` says whether this tracker holds the org writer lease and has read `org.events` since taking it. While it is `false`, a team create or an agent add or revoke will most likely answer `503` with `org_unavailable`, so a script that starts the tracker waits for `true` first, as `dev/check-teams.mjs` does.

`org_admin` passes every team role check. `kbl-tool team create`,
`member add`, `agent add` and the rest call these routes; `team create` and
`member add --subject` also write the Felix side
([Adding a team with no restart](design.md#adding-a-team-with-no-restart)).

**Ingest.** A token minted by `ingest add` reaches only the sources the log
records as its team's (`source_added` or `sources_connected`): their records,
roots, features, stored copies, secrets and saved state. A source no team owns
is closed to it, so add a team's sources before its worker starts. It is not
tied to one vendor; `ingest_sources` ties only the token file's workers, which
behave as before. A minted token cannot be revoked yet. Built.

A config names its team, and only sources the team owns are
read. Team blocks in the config are not built yet. One process may hold several blocks:

```json
{
  "teams": [
    {
      "team": "payments",
      "tracker": { "url": "http://127.0.0.1:8790", "token_env": "KBL_INGEST_TOKEN_PAYMENTS" },
      "github": { "token_file": "/run/secrets/github-token", "own_logins": ["kbl[bot]"] },
      "rules": [ { "name": "agent-ok", "repo": "acme/payments", "mode": "admit", "labels_all": ["agent-ok"] } ]
    }
  ]
}
```

Today's single-team config, with `tracker`, `github` and `rules` at the top,
stays valid and means the first team.

**Prerequisites in another team.** `work_post` with `work: "prerequisite"`
takes an optional `target_team`. Without it the target is the agent's own
team, as today. With it, the receiving team must have a grant for the agent's
team, and the rest works as in
[Prerequisites in another repo](#prerequisites-in-another-repo).

### Limits per attempt

The fold caps what one attempt may write: 200 decisions, 500 steps, 500
edits, 100 progress records, 100 context entries, 20 questions, 10
answers, 100 links, 4 different triage answers (a changed dependency list or split counts as a different answer), and 24 children and proposals together. A call over a cap is refused, and the first refusal in an
attempt is logged as refused, so a looping agent cannot fill the stream with
records or with refusals. Each field is also limited in size: text over 4 KiB
must be an artifact, and a title, command or reason is at most 4 KiB. A
question offers at most 8 options of at most 200 bytes each.

### Splitting and ordering

A large item is split by posting `split` children under it. They are live at
once and draw from the root's budget. To run them in order, the agent links
each child to the one it waits on with `work_link`; children with no edge
between them run in parallel. A child with an unfinished dependency is
Blocked, and becomes Ready the moment that dependency is done, because
readiness is recomputed from the fold and never stored. A person splits by
hand with the same records, which draw nothing from the budget. The parent
cannot complete while a child is open, except the `split` a feature's publish
opens from format 44: its children wait as a plan until a person approves it
([Approving the plan](design/feature-spaces.md#approving-the-plan)).

### Links across repos and sources

A link joins any two items, whatever tree, repo or source each is in: a
felix-blocks item can wait on a felix-gateway gap, or a GitHub issue on an
Azure DevOps work item. People link items of different trees freely; an
agent links across trees only through a prerequisite (below). The waiting
item is Blocked until the other one is done, the same as inside one tree.

The fold records a target for every imported root: a GitHub id (`org/repo#n`)
gives its repo, a GitLab id (`group/project#n`) the same, and an ADO id gives its `org/project`, which still selects
rules and spend. A GitHub or GitLab target is shown as a repo. A prerequisite has
its target, and any other item takes its root's. Jira ids name none, so
those items have no target. The dashboard's Blocked view (in the sidebar and
the palette, or `?view=blocked`) names each blocker with its own repo when it has one and differs from the
card's, else its source, so the board shows "waits on gw
(github:GetFelix/felix-gateway)" on the felix-blocks card and "waits on
j1 (jira)" for a Jira item. A blocker that is merged and only waits for its
release reads "waits on p1 release". The fold already holds all of this, so
the view is derived and adds no record. The item panel lists the same
blockers with their titles.

A dependency that is removed upstream is unlinked at the next poll that reads
the issue's links, if ingest's link made the edge. An agent cannot unlink:
only a person removes an edge an agent made. See Links under [Running the ingest worker](#running-the-ingest-worker) for when it stays.

### Files that overlap

Two open items that change the same files will conflict when the second one
merges. To see that early, an item can declare the files it expects to touch
in a `files` context entry: one path per line, relative to the repo root. A
path ending in `/` is a directory and covers every path under it; without the
`/`, `docs` names only a file called `docs`. Blank lines and lines starting
with `#` are skipped. An agent writes it with `work_context`, usually at
triage, and a person writes it with a `context` record.

```text
core/src/work_fold.rs
docs/
```

Paths are tidied before they are compared: `\` reads as `/`, a leading `/`
or `./` and repeated `/` are dropped, and `..` is resolved. A line whose `..`
climbs above the repo root is skipped. A last segment of `.` or `..` makes the
path a directory, as a trailing `/` does. Only `./`, `/` or `.` on its own
means the whole repo and overlaps every path declared for that repo; a line
that reaches the root another way (`a/..`) or is empty once tidied (`//`) is
skipped. Paths compare byte
for byte: there is no case folding and no glob matching, so `Docs/a.md` and
`docs/a.md` are different files and `src/*.rs` is a file with a `*` in its
name. An entry over 4 KiB is stored as an artifact, not inline, and is not
read for overlaps.

When the entries of two open items share a path (or one names a directory above
the other's file), the dashboard flags both rows ("1 file overlap") and the item
panel's "Same files" section names the other item and the shared files, and
suggests which should wait on the other. Held work goes first, then work in
review, then the rest; a tie goes to the item whose most recent `files`
declaration is older. The suggestion is advice: a person links the items with a
`linked` record, and the warning goes away. Agents cannot link across trees, and
two overlapping items are usually separate roots.

Only items whose roots land in the same repo are compared, so `README.md` in
two repos is no overlap; items with no repo are compared with each other.
Pairs already joined by links, directly or through other items, are not warned
about, since the order is recorded and the suggested link would be a cycle.
Neither are an item and its own descendants, since a split shares its parent's
files. Done and closed items are left out. The warning is computed from the
fold on read (`kbl_core::overlap`), so it adds no record and needs no format
raise.

The comparison is pairwise: every two declaring items in a repo, and every two
of their paths. The page computes it once per applied record, not per redraw,
and the panel shows at most 5 notes and 10 paths per note, with a "+N more" for
the rest. The row flag counts them all.

### Prerequisites in another repo

An agent sometimes finds that its item needs a change in another repo first: a
`felix-blocks` task needs a `felix-gateway` feature. `work_post` with
`work: "prerequisite"` handles it in one call:

| Field | Meaning |
|---|---|
| `target_source`, `target_repo`, `title`, `why`, `evidence` | A new proposal in that repo's Triage, with the reason and the steps that show it, records of the same tree as for a decision. `why` is shown with the proposal |
| `existing` | Instead of the five above: an item that already exists, to avoid a duplicate |
| `done_when` | `merged` (default) or `released`. `released` also waits for the release that carries the work. If the item already waits on the same prerequisite, the stricter ask stands: from format 5 the tracker answers a `merged` ask on a link that waits for a release without writing a record, so a retry with `merged` after `released` is not invalid |

One record does all of it:

- The proposal is created as an agent's proposal, so a person accepts it into
  the target repo like any other.
- The held item is linked to it and waits on it.
- The claim ends as `blocked`. It is not a release or a give-up, so it
  spends none of the item's two tries. The next claim resumes the same attempt
  with its decisions and `so_far`.
- It counts toward the attempt's 24 posts.

When the prerequisite is closed as merged, a link that waits for a merge frees
the item, and it is Ready again. `work_context` then lists what the item
waited on, with each prerequisite's stage, pull request and release. A link
that waits for a release stays blocked until a `shipped` record,
`{"kind": "shipped", "item": ..., "release": "0.4.0"}`, names the release that
carries the finished prerequisite. A person can write it. Ingest writes it for
a prerequisite it imported from GitHub whose pull request it saw merged: it
looks for the oldest stable release after the merge that contains it, within
the page bound in [Running the ingest worker](#running-the-ingest-worker). It
asks only for roots an open item's link is waiting on, so an ordinary merge
costs no release requests. The fold takes the record from people and ingest
only, and only for an item that is done. The tracker takes ingest's only when
the item's reported request has a merged status, and never over a release
already recorded. A person's `shipped` replaces any release recorded before,
ingest's included. An `existing` item that is already merged or completed but
has no release yet can still be named with `done_when: released`; any other
closed item is refused as `closed`. Completed covers work that is not a fix
too, so a `released` wait on it holds until a `shipped` is recorded or a person
removes the link. A person's `unlinked` drops a release wait. Re-opening the
prerequisite keeps it and clears the release, so the waiter waits for the next
one; dropping it would free the waiter on unreleased work. Accepting a finished
prerequisite applies from [format 5](upgrades.md#formats). If a person rejects
or dismisses the prerequisite, the held item goes to Needs you as "dependency
dropped".

### Known flaky checks

Many red checks are not the change's fault. A person keeps a list of known
flakes, and ingest re-runs a matching failure once before it counts.

| Route | Does |
|---|---|
| `GET /v1/work/flakes` (person token) | The list: name, check, pattern, tracking issue, and `hits`. From format 48 also `suspects`: checks that flipped on unchanged code ([below](#flake-suspects)) |
| `POST /v1/work/flakes` `{flake, check, pattern?, issue}` (person token) | `flake_set`. Adds an entry or replaces the one with that name, keeping its hits |
| `POST /v1/work/flakes/clear` `{flake}` (person token) | `flake_cleared` |

`check` is the failed check's name as GitHub shows it. `pattern`, when given,
must appear in the check's output (its title, summary and text, or a commit
status's description); with none, any failure of that check matches. `issue` is
the issue that tracks the flake. The list holds at most 100 entries, and the
records are [format 22](upgrades.md#formats), so they are refused until the
raise.

Every re-run, passed or not, counts as a hit on its entry, so a flake that
keeps firing is visible in the `hits` column and worth fixing. A passed
re-run is also kept on the item as `flake_retried`, with the entry's issue.
Matching reads the check's own output, not the job log; a failure that
shows only in the log does not match yet.

The GitHub credential needs Actions: write on the repo to re-run a job (a
fine-grained token) or the `actions: write` App permission. Without it the
re-run is refused and the check goes the normal way. Only requests the
worker already reads for an item are re-run, never one of another source's
roots.

### Flake suspects

A flaky check is usually found by a person noticing it, long after it has cost
reruns and fix attempts. From [format 48](upgrades.md#formats) the fold finds
candidates in records it already has. A check that failed on a head commit
(`check_failed`) and then passed on that same commit (`check_evidence`) changed
its result with no change to the code: a flip. Each failure flips at most once,
and a pass on a new head is a fix, not a flip.

The fold keeps each repo's flips per check in `check_flips`: the count, the
last 5 flipped heads, and the offset of the latest flip, for at most 200
checks; past that the check that went longest without a flip is dropped. A
check with 2 or more flips that is not on the flake list is a **suspect**.
`GET /v1/work/flakes` lists suspects under `suspects` (source, repo, check,
flips and heads), most recently flipped first, so a person can add the check to
the list with its tracking issue or have it fixed.

A suspect changes two things and nothing else:

- A `fix_check` opened for a suspect carries `flips` on its failure, and its
  purpose tells the agent to re-run the failed check once before changing code,
  and to finish without a change if the re-run passes.
- A `fix_check` whose failure later flipped uses no fix try, so a flaky check
  does not use up a request's `auto_fix_tries` before a real failure arrives.

Nothing is re-run, skipped or quarantined on the fold's own say: the flake list
stays a person's. Taking a check off the list (`flake_cleared`) says it is
fixed, so its flips start over in every repo.

### Failed checks become fix work

A red check that the flake list does not clear can go to an agent before it
goes to a person. From [format 23](upgrades.md#formats) ingest reports it as
`check_failed`: the request, the check's name and link, the head commit the
check ran on, and the end of the job's log (at most 4 KiB). The log comes from
GitHub's job log for an Actions job; for any other check, or when GitHub will
not give the log, it is the check's own output. Ingest follows GitHub's
redirect to the log (https only) without its token, reads the log as bytes whatever its
content type, and keeps only the last 4 KiB as it streams; past 32 MiB it stops
and the excerpt says it is not the log's end. Ingest reports a failure after
any flake re-run settles, so a pending re-run reports nothing, and once per
request, check and head commit, so a re-poll reads no log again. A report
refused with `format` (before the raise to 23) is tried again on the next
poll; any other refusal is not, so its log is not read again.

The tracker decides whether the failure is work. It opens a `fix_check` item
under the root when the team's `auto_fix_tries` (`KBL_AUTO_FIX_TRIES`, default
1) is more than the `fix_check` items that check already had on that request,
and none of them is still open. The item is ready at once, is handed out like
a fix (with the root's needs), and its claim reply names the request in `pr`
and the failure in `fix_check`; context entry `check_log` reads back the log
excerpt. The agent pushes to the same request. The failure is stored as
evidence on the root, not as a note.

While a `fix_check` for the failing check is open the root is not in Needs
you for it. Green checks, a request that is no longer open, or a different
request on the root close every open `fix_check` nobody holds. A red on
another check closes nothing, since a status names only one failing check. A
held one ends with its agent's `work_complete`, or, when its agent lets go
after the checks went green, it closes then.
When the fix's push fails the same check again and the tries are used, the
tracker records the failure without opening work and the root goes to Needs
you as before, with every failure's excerpt in its context (`check-failed-1`,
`check-failed-2`, ...). The note rule for a redo (`note_required`) still
applies from there. The same failure reported twice is refused as `duplicate`,
and a root keeps at most 32 failures; past that, failures go to a person. Zero
`auto_fix_tries` turns fix work off.

In the dashboard's Needs you list, a root waiting on a failed check shows
each try as a row: the check, the short head commit, the fix item it opened
(or that none was opened), a link to the job, and the log excerpt that try
saw. `dev/check-tracker-fix-check.mjs` drives a red check through the dev
stack to a claimed fix and a green head.

### A red default branch becomes fix work

When a repo's default branch goes red, the merges since it was last green are
the suspects, and one item fixes it. From [format 28](upgrades.md#formats) the
GitHub worker reads, each poll and after it has recorded this poll's merges,
the check runs and commit statuses on the head of each followed repo's
default branch. It counts only the checks the branch requires, as for a
pull request, else every check, and skips its own App's
runs and its own statuses as for a pull request. A pending or empty head
reports nothing; a head already read to green or red is not read again. When
the branch turns, it writes `main_status`: the repo, the head commit, `green`
or `red`, and for red the first failing check by name, its link and the end
of its job log (at most 4 KiB, or the check's own output). It writes only a
change, so a red that stays red across new heads is one record, unless
[other jobs](#the-jobs-behind-a-failure) fail. A report
refused with `format` is tried again on the next poll.

The fold keeps each repo's default branch (at most 64) and the roots whose
pull request merged into that repo since it was last green (at most 50). A
red with no open `fix_main` for the repo opens one: an accepted root at tier
0 that targets the repo, ready at once, with its own budget. Its claim reply
names the failure in `fix_main` (repo, head, check, link) with `suspects`,
the roots merged since green, and context entry `main_log` reads back the log
excerpt. A repeat of the state is refused as `no_change`, so one red opens one
item. Green closes the open `fix_main` nobody holds; a held one ends with its
agent's `work_complete`, or, when its agent lets go after the branch went
green, it closes then. Only the tracker actor writes `main_status`; a worker
tied to a source reports only that source's branches (`wrong_source`).

The dashboard's header shows each red default branch with its failing check,
and counts the merges made while it was red. It shows nothing while every
branch is green.

### Stopping the line

A red default branch already becomes `fix_main` work, but agents keep
claiming new fixes for the repo and pushing branches that fail on the same
break, which fills CI and the review pile. From
[format 56](upgrades.md#formats) a repo's line can be stopped: new work that
would push to the repo waits until a person restarts it.

- **Who stops it.** A person at any time, with `POST /v1/work/line/stop`
  (`line_stopped`, a reason of up to 500 bytes and an optional `fix` item), or
  from Home's **Stop a line** button or the command palette. A repo opted in with `POST /v1/work/line/settings
  {on_main_red: true}` (`line_set`, off by default) is stopped by the fold
  itself when it applies a red `main_status`, with cause `main_red`, naming
  the `fix_main` the red opened or found. The stop is part of folding that
  record, so a replay gives the same stop. A stop on a stopped line is
  `no_change`, and an agent can write none of the three records.
- **What waits.** Claims of `fix`, `test`, `update_branch`, `rework` and
  `spec_update` items whose root targets the repo, and of `fix_check` except
  under a `main_red` stop, where the failure is the request's own and its fix
  lands on its branch. Never held: the stop's `fix` and everything in its
  tree, any `fix_main`, and a review's fix on a request that is already open,
  which would strand the request. Triage, questions, reviews, analysis,
  architecture and retro carry on. A held item stays Ready; it is not Blocked
  and does not go to Needs you. Work an agent already holds is not taken back:
  its next `work_extend` answers with `line_stopped` (the reason and cause),
  and it may finish.
- **Where it shows.** Eligibility names `line_stopped` for an agent whose
  only Ready work is held, and `work_next` answers an agent that found
  nothing with `lines_stopped`: each stopped repo holding Ready work, with
  its reason. Home shows the stop above everything else, with what waits,
  the fix and Restart, and the header says "line stopped" in place of "main
  red" for that repo.
- **Restart.** A person writes `line_restarted` with why, from
  `POST /v1/work/line/restart` or Home. A green default branch does not
  restart a line on its own: a green after a flaky failure may not mean the
  cause is gone. The reply says how many items were `waiting`. The line keeps its last 20 stops with when and why each
  ended (`GET /v1/work/lines`).

KBL does not control git: a person can still merge in GitHub while the line
is stopped. From format 57 the [auto-merge](#auto-merge) kill switch stops
a line too, with cause `kill_switch`. A stop by CI queue depth is planned
(#452).

| Record | Written by | Holds |
| --- | --- | --- |
| `line_stopped` | A person | The repo, the reason and an optional fix item. Format 56 |
| `line_restarted` | A person | The repo and why. Format 56 |
| `line_set` | A person | The repo and `on_main_red`. Format 56 |

### The jobs behind a failure

A repo often requires one check that only sums up the others: a job that waits
for every job of its run and fails when one of them did. Under its name every
breakage looks the same, and its log says nothing. The required checks still
decide whether a head is red. What is reported is the jobs behind the red:
the required checks that failed, and each job that failed in the same Actions
run before a failed required one started. GitHub does not say which jobs
another waited for, so the order of their times stands in for it. Without a
known required list, every failed check is behind the red.

- **The check named.** `pr_status`, `check_failed` and `main_status` name the
  first by name of the jobs that no other failure of the run came before, so
  the link, the log excerpt and the flake list read the job that broke.
- **`jobs`.** From [format 64](upgrades.md#formats) `check_failed` and
  `main_status` also carry `jobs`, the names of every job behind the red (at
  most 50). Below 64 ingest sends the same records without it.
- **A red default branch whose jobs change** is written again: the repo's
  jobs, head and log stay current, and a job that did not fail before opens a
  `fix_main` when none is open. Its head is read until its checks settle.

### Failures inherited from the default branch

From [format 45](upgrades.md#formats) a check that fails on a request while
the repo's default branch is red on the same check is not the request's to
fix. The fold looks at the repo's last `main_status` when `check_failed`
arrives: if it is red and names that check, the failure is recorded with
`inherited`, the `fix_main` that owns the break, and no `fix_check` opens,
so no agent tries to repair someone else's break on the wrong branch and no
fix try is used.

From [format 64](upgrades.md#formats) the two are compared by the
[jobs behind them](#the-jobs-behind-a-failure): the failure is inherited only
when every job that failed on the request failed on the default branch too. A
failure recorded as inherited is read again when more jobs of the same head
fail. Where one side names no jobs, the checks are compared by name.

- **The root waits on the default branch.** While that `fix_main` is open on
  a red branch, the root is not in Needs you for the failure. A different
  check red on main changes nothing: the request's failure is its own.
- **Green brings the fix in.** When the default branch turns green, each
  root whose open request is still red on a check it inherited from that
  `fix_main` gets an `update_branch` (`main_green: true`, context entry
  `main_green`), paid from its budget like a conflict's. Its agent merges the
  default branch in so the check runs on the fix. If the check fails again on
  the new head, main is green, so the failure is the request's and becomes
  `fix_check` work as usual.
- **When nothing can run.** If the root's budget cannot pay for the update,
  or it has had its updates, the root goes to Needs you as a failed check.

Below format 45 every failure opens fix work as before.

### Asking for a fix

The automatic path can leave a red check with no agent on it: the tries are
used up, the failure waits on the default branch, or a fix ended with the
check still red. From [format 64](upgrades.md#formats) a person can press
**Have an agent fix this**, with an optional note, on a root whose open
request has a failed check (in Needs you and in the item's actions) and on a
red default branch (on Home).

- **What opens.** `POST /v1/work/fix-check` writes `fix_asked`, and the fold
  opens a `fix_check` under the root for the check the request fails now. It
  carries the last failure recorded for that check, with its log as
  `check_log`. `POST /v1/work/fix-main` writes `main_fix_asked`, which opens a
  `fix_main` with the red's log as `main_log`; requests that waited on the
  last one wait on this one. The note is context entry `asked`, and the fix's
  purpose says to read it first.
- **One fix at a time.** While a fix for the check or the branch is open,
  none is added. The open fix takes the note, as any note on an item, and one
  that stopped because its tries were used gets a fresh set. The reply is
  `{fix, opened}` either way, and the dashboard links to the open fix.
- **Limits.** Only a person may ask. A `fix_check` is paid from the root's
  budget (`over_budget`, `too_deep`) but uses no `auto_fix_tries`. A request
  or branch that is not red is `not_failing`, and a closed item is `closed`.
  A [stopped line](#stopping-the-line) holds the fix like any other.
- **No recorded failure.** When the request is red but ingest recorded no
  failure of that check, the fix opens with the check's name and link from
  the request's status, and its purpose says there is no `check_log`. A
  default branch ingest never reported red is `not_failing`: nothing says
  what to fix.

### A stalled pull request becomes update work

A pull request that conflicts with its base after other merges, or that still
merges but no longer builds against the default branch, would otherwise sit
open with nobody on it. From [format 29](upgrades.md#formats) the GitHub
worker puts the request's `mergeable` on `pr_status`: `clean`, `conflicting`,
or nothing while GitHub has not computed it (GitHub starts computing on the
first read after the base moved). A read while it computes keeps the value
the log already holds for that open request, so it writes nothing new. A
request that is not open carries none.

A tracker-written status that shows the root's open request `conflicting`
opens one `update_branch` child when none is open for that request: accepted,
ready at once, handed out like a fix, and paid from the root's budget, at most
16 per root. Its claim reply names the request in `pr` and `update_branch`,
gives the root's `pr_branch`, and context entry `branch_conflict` reads back
the status that showed the conflict. The agent merges the default branch into
the request, resolves the conflicts keeping both sides' intent, pushes to the
same request, and names in its report every hunk where it had to choose one
behaviour over another. A repeated conflict opens nothing more. A status that
shows the request `clean` with green checks (or none), or not open, or a
different request on the root, closes every open `update_branch` nobody holds.
A held one ends with its agent's `work_complete`, or, when its agent lets go
after the request became mergeable and green, it closes then. While the
request conflicts, green checks do not close a `fix_check`: they ran on a
merge that no longer exists.

A request can merge cleanly and still fail against the new default branch.
The worker remembers the request, head commit and GitHub's test merge commit
(`merge_commit_sha`) the last time the checks were green. When a check fails on
that same head after the merge commit moved, which means the base moved and
the checks ran again on the new merge, `check_failed` carries
`semantic_conflict`. The tag goes on the failure and on the `fix_check` it
opens: the claim reply's `fix_check.semantic_conflict` and its purpose tell
the agent to look first at what the default branch changed, the context
`check_log` says so too, and its dashboard card shows "Semantic conflict"; a
card whose open request conflicts adds "conflicts" to its pull request. A
log below 29 refuses both fields; the worker then writes the status without
`mergeable` for the rest of the poll and the failure without the tag. Only
GitHub is read for this; the GitLab worker writes no `mergeable`.

### Prerequisites become upstream issues

A new prerequisite lives only in the tracker until someone files it in the
target repo. From [format 6](upgrades.md#formats) ingest can do that. It opens
an issue for a prerequisite when all of these hold:

- it was made by a `prerequisite` post (a deferred review finding is not one);
- a person accepted it after the log was raised to 6 (an acceptance by the
  tracker, or from before the raise, does not count; accept it again);
- an intake rule whose `repo` is the target repo has `open_prerequisites: true`;
- it is open and has no upstream issue yet.

`GET /v1/ingest/roots` lists such prerequisites under `prerequisites`. At the
end of a poll ingest opens the issue in the rule's `repo`, with the
prerequisite's title, its `why` and a last line `kbl-prerequisite: <item>`. Any
line in `why` that starts with `kbl-prerequisite:` is dropped, since an agent
wrote it. With `link_waiter: true` on the rule the body also says "Needed by"
the waiting root's issue. It is off by default so an issue in a private repo is
never named in a public one. It then writes `imported` with the existing item and
the new issue's id, which makes the prerequisite an imported root: closing or
editing the issue reaches it like any other, and a pull request for it is
followed. No intake rule takes it out of scope, since a person already
accepted the work.

Before it sends the request, ingest saves its intent to the versioned ingest
state. If another ingest process saved since this one loaded, the save fails
and this process opens nothing that poll. If ingest stops between opening the
issue and that write, it remembers the issue in its saved state and writes the
tie on the next poll. If only the intent was saved, the next listing of the
target repo shows an issue by one of `own_logins` whose last marker line names
the item, and ingest ties that one instead of opening another; an intent that
no listing explains is retried at the next reconcile. A marker issue for an
item already tied to another issue is logged as an orphan and left for a person
to close. Markers count only in issues by `own_logins` in a repo whose rule has
`open_prerequisites`. The fold checks the rest: it refuses the tie unless the
item is a prerequisite a person accepted, the issue is in the repo it targets
(owner and name compared without case), and the item has no issue yet.

This is the only cross-tree link an agent can make, and the tracker checks it
before the fold sees the record. A new prerequisite must target a source and
repository the agent's [grants](#running-the-tracker) name, or those its own
tree works in. An `existing` item must be in its own tree or in a source and
repository its grants name, and an item it cannot see is refused as
`unknown_item`, the same answer as one that does not exist. The plain
`work_link` call still refuses another tree (`cross_root`). Cycles are refused across trees too.

#### Found at triage

Finding the other repo's work before anyone builds is cheaper than finding it
halfway through a fix. So the agent that holds an item's triage work looks for
it, and posts it with the same call, naming the triage item it holds:

```json
{
  "item": "gh-812-t",
  "key": "need-cas",
  "work": "prerequisite",
  "target_source": "github",
  "target_repo": "GetFelix/felix-gateway",
  "title": "gateway needs a CAS call",
  "why": "the client cannot swap two blocks atomically without it"
}
```

The fields, the grants and the caps are the ones above. Two things differ:

- **The item under triage waits**, not the triage item. It is Blocked until
  the prerequisite is done, so no build claim is handed out for it. If an
  agent already holds the item, that claim goes on and the next one waits.
- **The triage claim goes on.** The agent still answers with `work_triage`
  and completes the triage item. Nothing is charged by this call; triage
  reports its cost when it completes.

The reply says so:

```json
{
  "item": "gh-812",
  "status": "waiting",
  "claim": "held",
  "triage": "gh-812-t",
  "prerequisite": "w3f9a1c04e7b25d8816a0",
  "created": true
}
```

The same call again answers `created: false` and writes nothing. A person who
disagrees removes the link (`unlinked`) and rejects the proposal.

This needs log format 3. Until a person
[raises the format](upgrades.md#upgrade), the call is refused with `format`
and nothing waits.

### Questions with choices

A question can offer options. `work_ask` takes `options` (at most 8, each at
most 200 bytes, none repeated) and a `default`, which must be one of them. A
person picks one with a key, or types something else. Free text is always
offered, and it is stored exactly as typed. Nothing reads it: the tracker runs
no model, so it never decides what a person meant.

An answer, from the dashboard or from `work_answer`, is one `answer` record
with either `chosen` (one of the options) or text, never both. An answer with
neither takes the question's `default`. The fold then does two things:

- It appends one claimable `resume` item under the asking item. The item
  carries three context entries: `question`, `answer` and `so_far`, which is
  the asker's last decision on that attempt. Any eligible agent may claim it,
  not only the one that asked, and `work_context` reads the three entries.
- It ends the asker's hold on the item at no cost to its tries. The asking
  item stays out of Ready while its resume item is open, so no one claims it
  beside the agent doing the resume work. When that is done, the item is Ready
  again.

Asking ends the attempt's hold once answered, so `work_ask` takes the
attempt's `usage` since its claim or its last ask, and the fold charges
it then, like a release does. A later release or give-up reports only the usage
since the ask, so nothing is charged twice. The cost floor applies to
each ask as to each claim end, so a claim that asks and then ends pays the
floor twice. A resume item sits one level below the asking item and obeys the root's
depth cap (`too_deep`). If the asking item was never accepted, as with an
unclear triage, its resume item exists but is not claimable until a person
accepts the item.

A second answer to the same question appends nothing: the question is no
longer open, and the call is refused.

If the answer says the work belongs in another repo, the person sends
`moves_to` with the source, repo and a title. The fold then creates a
[prerequisite](#prerequisites-in-another-repo) there instead of a resume item:
a proposal in that repo's Triage, with the asking item waiting on it. The
answer's text is the reason shown with the proposal. Routing a question to the
people who own a repo waits for roles (#120); until then every question goes
to My queue.

### Questions and waits free the agent

From format 14 an agent that needs a person, or something outside KBL, lets
go of the item instead of holding it while it waits:

- `work_ask` ends the claim. The item waits in Needs you and the agent can call
  `work_next` for other work. The claim it ended is given back, so asking never
  uses one of the attempt's two tries. A plain answer sends the item itself
  back to Ready with `question` and `answer` in its context, for whoever claims
  it next. An answer with `moves_to` still creates the prerequisite.
- `work_release` with `why: waits_on_person` or `why: waits_on_outside` (no
  credit, an outage) also gives the claim back. The item is not handed straight
  to another agent: it moves into Needs you as flagged, with the release's
  `reason`, until a person moves it out. `why: failed`, the default, uses a try
  as before, and a give-up always does.
- An agent whose claim lapsed while it waited (a long build, a host that went
  quiet) may still ask, or release as a wait, once, as long as nobody claimed
  the item since. The reply says `late: true`. Anything else after a lapse is
  refused as before.

- Triage that marks an item `unclear` opens a question on it the same way. A
  person may have accepted the item before triage finished, and an agent may
  already hold it. From format 27 that agent's hold ends too, with its claim
  given back, so no item is both held and waiting on a person. Below 27 the
  holder keeps it. Its next write is refused as `not_holder`.

Only failures count toward the two tries. An agent that calls a failure a wait
gains nothing: every wait stops in Needs you until a person acts, and questions
stay capped at 20 per attempt.

### The ask budget and assumptions

From format 46 each tree has an ask budget: the questions its agents may put
to a person, 5 unless a person sets another number. Every `question` under the
root draws one, whichever item asks. When none is left, `work_ask` is refused
as `asks_spent`, the claim stands, and the agent decides instead: a `decision`
with `assumed: true`, naming the question it would have asked and what it
assumed. The work goes on and the person sees the choice afterwards, at the
handoff and in the review, rather than before.

- `POST /v1/work/budget` takes `asks`, the questions left. Left out, the count
  stands, so raising a budget's cost does not reset it. A root with no budget,
  such as one made before budgets existed, asks freely.
- The root lists the first 20 assumed decisions of its tree, with the question,
  the choice cut to 200 bytes and the why cut to 500, and counts all of them.
  Every one is still a decision on its path, whole in the log.
- `work_context` answers with `assumptions` and `assumed_total` once the tree
  has any, for whoever resumes the work and for the reviewer, whose procedure
  checks each one.
- The dashboard's handoff says how many assumptions the attempt made and lists
  them, and the story marks each decision that was assumed.

An agent may mark a decision assumed while it still has asks left. That is the
point: a choice a reviewer can easily undo should not hold the work for a
person. The budget only stops a tree that would otherwise wait on every one.

Agents must ask through `work_ask`, never through their host's own chat or
question prompt. Nobody watching the tracker sees a chat question, and a session
`dev/agents.mjs` started runs without a terminal, so it would wait forever.
Every `work_next` reply carries a `questions` line that says so, and so do the
`kbl-mcp` tool descriptions.

Triage can mark an item `unclear` with a reason, `scope`, `repo` or
`acceptance`. The item then reaches a person as a question in Needs you
("unclear"), not as Ready work, even after someone accepts it, and an agent
that already holds it lets go (format 27). The person's answer starts resume
work like any other.

Questions that fold before this existed carry no options and their answers
start no work, so older logs fold as they did.

What each new route and record lets a caller do:

| Route or record | Who can write it | What an agent could steer |
|---|---|---|
| `question` with `options` and `default` | The agent holding the item | The wording a person sees. Counts and sizes are bounded, and the existing 20 questions per attempt still apply |
| `answer` with `chosen` | A person, or an agent holding a `question` item under the asking item | Which option is recorded. It must be one the question offered |
| `answer` that starts resume work | The same | The text the resume agent reads, as any answer can. There is one resume item per question |
| `answer` with `moves_to` | A person only. The agent route refuses it (403) and the fold refuses it from an agent (`actor_not_allowed`) | Nothing directly. An agent can shape the question a person reads, but only the person puts work in another repo's Triage |
| `triaged` with `unclear` | The agent holding the triage item, or a person | That an item waits for a person. It cannot make an item Ready or move it to another repo |
| `prerequisite` from triage | The agent holding the triage item | That the item under triage waits on work in a repo the agent's grants name, and that a proposal appears in that repo's Triage. A person accepts or rejects the proposal, and can remove the link |
| the `resume` item | The fold only. `work_post` does not accept it | Nothing: no caller creates it |

### Standing rules

A repo has rules every agent on it must follow: where to work, where builds go,
which git commands are off limits, what to run before a push. Without a place
to keep them, each brief repeats them and drifts. The tracker stores them once
and sends them with every claim, so a brief carries only the issue.

Rules have two parts, each optional:

- `text`: what the agent must follow, inline and at most 8 KiB. Rules are
  never an artifact: a claim must carry them as written, and a short summary
  is enough.
- `checks`: commands to run before pushing, at most 20, each at most 500 bytes.
  The agent runs them. The tracker never does.
- `ci` (format 36): the CI check that runs a command, as `{command: check}`.
  Each key must be one of the same record's `checks` and each name 1 to 200
  bytes, or the record is refused as `bad_check`. A request is not
  `merge_ready` until every mapped check is `passed` in the
  [check evidence](#check-evidence-on-the-head-commit) on the reviewed head,
  so the agent saying it ran `cargo test` is not enough. A mapped check the
  evidence leaves out counts as `not_run`. `ci` travels with `checks`: a
  root's `checks` override the repo's mapping too, and a record that sets
  only `vocabulary` keeps it.

A person sets them with `POST /v1/work/rules {source, repo, root?, text?, checks?, ci?}`,
which writes a `rules_set` record. Without `root` the rules are the repo's; with
it they are that root's own. The latest record for a scope wins and its offset
is the version. A record can set one part and leave the other alone. For an
item, the root's parts override the repo's part by part: a root that sets only
`checks` keeps the repo's `text`, and a root's `checks: []` clears the repo's
checks for that root. A record with empty `text` and no checks removes its
scope, so a root falls back to the repo's rules and the scope's slot is free. At most 500 scopes have rules.

Every claim reply, and so the `work_next` tool, carries what is in effect. The
`work_rules` tool reads the same for an item the agent holds:

```json
"rules": {
  "text": "One worktree per lane, off origin/main. ...",
  "checks": ["task lint", "cargo test -p felix-storage"],
  "version": 412,
  "repo_version": 380,
  "root_version": 412
}
```

`rules` is `null` when nothing is set. `version` is the newest record that
contributes, so an agent that resumed a claim can tell its rules changed.
Agents read rules and cannot write them: the fold takes `rules_set` from a
person only, and the tracker refuses it from an agent or the ingest token.

For example, the Felix workspace's lane rules, summarised:

```json
{
  "source": "github",
  "repo": "GetFelix/felix",
  "text": "Work in your own git worktree off origin/main, named <lane>-<issue>. Export CARGO_TARGET_DIR (one per worktree) before any cargo or git command. Never git stash, never force-push, never run git in the main checkout. Commit with the personal email and no AI attribution lines. Pass -R GetFelix/<repo> on gh writes. A regression test must fail with the fix reverted. Docs ship in the same PR.",
  "checks": ["task lint", "task docs:evidence", "cargo test -p <crate>"]
}
```

The full file is longer: machine limits, scratch directories, review and merge
steps. Keep the rules to what fits in 8 KiB. A root can add its own `checks`,
for example the one crate a fix touches, without repeating the rest.

### Review as work

A review is claimable work with a reviewer tier. KBL never runs a model:
the tier is a name such as `fast` or `deep` that says which kind of reviewer
should claim it, and the agents decide what each name means.

```mermaid
flowchart LR
    PR[Request opens<br/>pr_status: open] --> F[First-pass review<br/>tier fast]
    F -->|finding: fix| X[Fix, child of the root<br/>for the author]
    F -->|finding: defer| D[Proposal<br/>a person accepts]
    F --> L[Final review<br/>tier deep]
    X --> L
    L -->|finding: fix| X2[Fix, child of the root]
    X2 --> L2[Fresh final review<br/>waits for the fix]
    L --> V[Verdict: merge or block]
    L2 --> V
    V --> P[A person merges]
```

- **Created with the request.** When ingest reports an item's pull request
  open, the tracker adds two `review` children under the root: a first pass
  for the first configured tier and a final review for the last. The final
  waits for the first, and for every fix the first pass asks for, so it reads
  the tree with the fixes in. Each request gets them once, and a root has at
  most 8 review items, fresh final reviews included. A person or an agent
  cannot create one.
- **Claimed by tier.** The tiers are `KBL_REVIEW_TIERS` (default
  `fast,deep`, at most four), one ready stream each (`work.review.r0` to
  `r3`). `work_next` gives a review only to an agent that names its tier in
  `review_tiers`, so ordinary work never blocks behind a review and a review
  never reaches an agent that did not ask. An unknown tier is refused.
- **Never your own work.** An agent that claimed the root, or any fix or
  resume under it, is never given a review of that tree. The tracker skips
  it, and the fold refuses the claim as a second check. An agent that takes a
  fix a review asked for becomes an author too, so it cannot give the final
  review.
- **Findings are records.** `work_finding` writes severity (low, medium,
  high, critical), file, line, title, the scenario that goes wrong, and a
  verdict. A review holds at most 40 findings, a file is at most 400 bytes, a
  title 200, a scenario 4096. A finding is about the request the root still
  reports; a review of an older one is refused.
  - `fix` becomes a child of the root, accepted and ready, that draws one
    item from the root's budget. Its claim reply gives the request's branch,
    so the author goes on from there. Any agent may take it, the author
    included. It is done when its attempt is, since it lands in the request.
    A fix filed by the final review makes one fresh final review, however
    many fixes it asks for. It waits for them, so the verdict that can lead
    to a merge always reads the tree with the fixes in. The review that asked
    for them ends with a `block`.
  - `defer` becomes a proposal in the root's repo that waits in the
    Proposed column for a person. It draws nothing from the budget.
  - `dismiss` is recorded and does nothing else.
- **Revert checks.** A fix's `decide` call can carry `revert_check`: the test,
  whether it failed with the fix reverted, and whether it passed with it
  restored. The attempt lists the decisions where both held, so the
  dashboard shows which fixes a test guards.
- **Checks.** A repo with [review checks](#review-checks) gets one more
  review per check the request's changed paths match, each for one concern.
  The final review waits for them. They have a cap of their own and do not
  count toward the 8.
- **Verify.** A root with [holdout scenarios](#holdout-scenarios) also gets
  a verify review once CI settles green, which runs them. It has a cap of
  its own and does not count toward the 8.
- **The verdict.** A final review ends with `work_verdict`, `merge` or `block`
  and a reason, and cannot complete without one. A merge is refused while a
  fix a review asked for is open. The verdict sits on the root with the
  request it was about, and goes stale if the root reports another. From
  format 35 it also names the head commit the review read: the `head` the
  reviewer passes, or else the one CI last settled on (see
  [Check evidence](#check-evidence-on-the-head-commit)). A `head` other
  than the one CI last settled on is refused (`stale_head`). The dashboard
  shows the verdict; `merge_ready` is true only while that same request is
  open with green checks, no review fix open, and check evidence on the
  verdict's own head that has at least one pass and no failure. Merging
  stays a person's action, and nothing in this flow closes the root.
- **A push after the verdict.** When CI settles green on a head other than
  the one a merge verdict read, `merge_ready` goes false and the root gets a
  fresh final review of the same tier, one however often CI settles again,
  within the 8 review items. Its verdict on the new head makes the request
  ready again. A red head waits for its fix to go green first.

### Holdout scenarios

From format 37 a person can set holdout acceptance scenarios on a root or a
feature: up to 20, each a name of at most 120 bytes and a text of at most
2048 that says what to check. The agents that build the change never see the
text, so they cannot write to it; an agent that did not work on the tree runs
them and records what happened.

- **Set by a person.** `POST /v1/work/scenarios {item, scenarios}` writes
  `scenarios_set`. An agent's is refused. A root's own scenarios apply to it;
  a root with none takes its feature's. Names are plain and unique. An empty
  list removes them. Setting new ones makes every result on the old ones
  stale.
- **Where the text lives.** Only in the `scenarios_set` record, which the
  tracker and person viewers read. The fold keeps the names and the record's
  offset. No claim reply, context read, purpose or fix carries the text, and
  it never goes to the artifacts cache, which any agent of a run can read.
- **One verify item per head.** When check evidence on a request's head is
  green and the request has had a final review, the fold opens a `review`
  child of pass `verify` with that review's tier, for that root, request,
  head and scenario version. At most one is open at a time and at most 8 a
  root. A red head opens none, and a new head or new scenarios cancel the
  open one and open a fresh one.
- **Never an author.** The same exclusion as a review: an agent that worked
  on the tree is never given the item, its claim is refused, and the read is
  `403`. The claim reply names the head and version; the holder reads the
  text with `work_scenarios`, and only while it holds the item. The
  `kbl-verify` procedure comes with the claim.
- **Results.** `work_scenario_result` records `passed`, `failed` or `unknown`
  for one scenario, with a note of at most 500 bytes and a link. A result on
  another head is `stale_head`, a second one for the same scenario
  `duplicate`. The item completes once every scenario has one. A finding is
  refused on a verify item, since its text would reach the fix.
- **A failure becomes fix work.** A `failed` result opens a fix under the
  root that names the scenario only, draws one item from the root's budget,
  and lands in the request like a review's fix.
- **What it holds.** `merge_ready` needs every scenario `passed` on the
  verdict's head and the current version. A push to a new head makes the
  results stale until a fresh verify item passes them.

A feature's scenarios take effect only for a root under it that reports a
request, which no root does yet.

From format 43 a feature's spec names its scenarios as the proof of its
requirements, `<!-- kbl: scenario:"Old orders go" -->` under a heading, and
publishing the spec is refused while a requirement names no proof or a
scenario name is not one the feature holds
([spec editor](design/spec-editor.md#requirements-and-their-proof)). The
scenario's text stays where it is; the spec carries only the name.

### Review checks

One reviewer reading a whole request for everything misses the things only
one part of the code needs: a migration that locks a hot table, a frame the
old clients cannot read, a permission check left off a new route. From
format 47 a person can give a repo named review checks, each scoped to the
paths it is about, and each matching request gets one reviewer per check.

- **Set by a person.** `POST /v1/work/review-checks {source, repo, checks}`
  writes `review_checks_set`. Each check is `{name, paths, tier?, text}`: a
  name unique in the repo of at most 64 bytes, 1 to 20 globs read as in
  [risk lanes](#risk-lanes), an optional reviewer tier, and what to look for
  in at most 2000 bytes. A repo has at most 16. A check with no name, text or
  glob, a repeated name, a glob that names no path or a tier that is not a
  name is `bad_review_check`; the route also refuses a tier that is not one
  of `KBL_REVIEW_TIERS`, since no agent could claim its reviews. The latest
  record for a repo replaces the earlier, and an empty list removes them.
- **Opened from the changes.** When ingest records the paths a request's
  head changes (`pr_changes`), the fold opens a `review` child of pass
  `check` for each check a changed path matches, with the check's tier or
  else the request's final review's. A list upstream cut (`truncated`)
  matches every check, since the cut paths may be the ones a check covers.
  Each request gets a check once, so a later head adds only the checks its
  new paths match. At most 4 open for a request and 12 for a root, in the
  order the checks are listed. A check with no tier of its own opens when
  the final review is proposed, if that comes later.
- **The final waits.** The request's open final review waits on each check
  review, as it waits on the first pass, so the verdict that can lead to a
  merge comes after every check the request touched has been read.
- **The brief.** The item keeps the check's name and text as they stood when
  it opened, the first 20 matched paths, how many matched, and the version
  of the checks. The claim reply and `work_context` carry them, and the
  purpose tells the reviewer to read only for that concern.
- **Findings.** As a first pass: `fix` becomes a child of the root the final
  review waits for, `defer` a proposal, `dismiss` nothing. A check review
  gives no verdict and completes without one. The same exclusion as any
  review keeps the request's authors off it.

| Record | Written by | Holds |
| --- | --- | --- |
| `review_checks_set` | A person | A repo's review checks. Format 47 |

### Best of N

A hard fix is often better tried several ways than retried one way. From
format 51 a person can have a fix root tried by up to four agents at once,
each on its own branch, and have a reviewer pick the one to go on from
before any request opens.

- **Set by a person.** `POST /v1/work/contenders {item, n, tier?}` writes
  `contenders_set` on an accepted fix root nobody has claimed, with no
  request and no open child. `n` is 2 to 4; `tier` is the reviewer tier of
  the select review, the final review's when left out, and the route
  refuses one that is not in `KBL_REVIEW_TIERS`. Once per root.
- **Contenders.** The fold opens `n` `fix` children, "Contender k of n",
  with the root's tier and class, and a `review` child of pass `select`.
  All of them come out of the root's item budget; a tree without room is
  `over_budget`. The root waits on the select review.
- **One try each.** A contender pushes a branch (`work_progress` with
  `branch`) and opens no request: a `pr` on one is `contender_pr`. It
  cannot complete without a branch, and it closes as completed when it
  does, since its branch is read, not merged. An agent that worked one
  contender is never handed another (`same_contender`), so the tries are
  independent.
- **The pick.** The select review is Blocked until every contender has
  closed, so a person can drop one that went nowhere. Its holder reads the
  contenders and their branches from `work_context` and ends with
  `work_select {winner, why}`, which writes `selected`: the winner must be a
  contender of the same root that completed with a branch, and a root takes
  one pick (`not_a_contender`). The review cannot complete without it, and
  as with any review, an agent that worked the tree, any contender
  included, never holds it.
- **Going on.** The root keeps the pick as `selection` (winner, branch, why,
  review, offset) and its `branch` becomes the winner's. Once the select
  review closes the root is Ready; its holder sees `selection` in
  `work_context`, opens the one request from that branch, and the usual
  first pass, checks and final review read it. A merged root's
  [provenance](#provenance) carries the selection.

| Record | Written by | Holds |
| --- | --- | --- |
| `contenders_set` | A person | The root, `n` and the select review's tier. Format 51 |
| `selected` | The select review's holder | The winning contender and why. Format 51 |

### Check evidence on the head commit

The author of a change should not be the one who says its checks passed.
From format 35, ingest records each check's result on a pull request's head
commit as `check_evidence`, written by the tracker on its behalf: an agent's
or a person's is refused. It names the request the root reports, the head
commit, and up to 50 checks, each `passed`, `failed` or `not_run` with its
link. A skipped or neutral check is `not_run`, never a pass. GitHub and
GitLab report it.

- **When.** Once every counted check on the head has a result and any flake
  re-run has settled. The same checks count as for `pr_status`: the branch's
  required checks when they are known, and never a check run or status
  written by KBL's own credential. Where the required checks are known, the
  other checks that passed or did not run are listed after them, up to the
  bound, so a rules check may name one; another check that failed or has no
  result is left out, and never makes the head red. Ingest writes it before
  the status, so a green status for a new head never stands beside the old
  head's evidence.
- **Once per result.** The same request, head and results again is a
  duplicate. New results on the same head (a re-run) replace the old.
- **What reads it.** The review verdict binds to its head, `merge_ready`
  needs it green on that head and needs every rules check with a `ci`
  mapping `passed` in it, and a push after the verdict opens a fresh final
  review.
- **GitLab.** A finished head pipeline (`success` or `failed`) is evidence on
  the commit it ran, one check per job. A job that failed but may fail, was
  skipped, waits for a hand or was cancelled is `not_run`. Jobs past one page
  are no evidence, and neither is a pipeline still running.

Threat model: a reviewer is an agent, so everything it writes is bounded and
attributed to its token. It can fail to find a bug or recommend a merge it
should not, which is why the verdict is advice. It cannot merge, close, accept
its own proposal, or review its own work. Two tokens run by one person count
as two agents, so keeping an author and its reviewers on separate tokens is
the operator's job.

### Verified tests

A fix's [revert check](decision-replay.md#what-gets-recorded) is the agent's
claim. CI can run it again, so that "the test fails without the fix" is not
taken on the author's word, as [check evidence](#check-evidence-on-the-head-commit)
does for "the checks passed".

**The job.** A repo adds the job from [ci/](ci/): for GitHub Actions
[kbl-revert.github.yml](ci/kbl-revert.github.yml), for GitLab CI
[kbl-revert.gitlab-ci.yml](ci/kbl-revert.gitlab-ci.yml) with
[revert-check.gitlab-ci.yml](ci/revert-check.gitlab-ci.yml). KBL's own repo
runs `.github/workflows/revert-check.yml`.

1. The `kbl-fix` and `kbl-test` procedures end a commit with
   `Kbl-Revert-Test: <test>` for each test a decision's `revert_check` names.
   `kbl-tool revert-check --list` reads them from the commits of the request,
   newest first, at most 8. A name is at most 188 bytes, so the check's name
   fits in 200, does not start with `-` and holds no `$`.
2. `kbl-tool revert-check --base <commit> --head <sha> --test <test>` checks
   out the head aside, restores every changed file no test glob matches to its
   content at the merge base, and runs the test, which must fail. It then runs
   it at head, which must pass. The command is split on spaces and run without
   a shell.
3. The job is named `kbl-revert: <test>`, so its result is an ordinary check.
   A test that does not build with the change reverted counts as failing
   without it, and the job's summary says so.

A repo sets the command and globs in `.kbl/revert-check.toml`, which is read
at the merge base:

```toml
command = "cargo test {test} -- --exact"
passed_output = "test {test} ... ok"   # optional
tests = ["tests/**"]              # optional
```

Without `tests` the globs are `tests/**`, `**/*_test.*`, `**/test_*.*`,
`**/*.test.*` and `**/tests.rs`. Some runners exit 0 when no test matches the
name, as `cargo test` does; `passed_output` is text the run at head must then
print. Make the command match one test exactly: a filter such as cargo's
matches substrings, and any one of the tests it picks failing would count. The
test has to be in a file the globs match, since one beside the code, such as a
Rust `mod tests`, is reverted with it.

**What is verified.** A decision's revert check is verified when the root's
check evidence on the request's head has a `passed` check named
`kbl-revert: <test>`, byte for byte. The story gives `revert_check.verified` as
`true`, `false` (the check failed) or `null` (no result), with its `url`. It
is read from the evidence each time, so a push takes it away until CI has run
the new head. Nothing is verified when the request changes a file that decides
what CI runs (the built-in paths of [risk lanes](#risk-lanes), which include
`.kbl/`), or when the head's changed files are unknown or cut short.

Where branch protection names required checks, ingest still records the
`kbl-revert:` ones, which no rule can list by name. On GitLab the tests run in a
child pipeline, and ingest reads its `kbl-revert:` jobs when the head pipeline
has a `kbl-revert-list` job.

**Requiring it.** A person sets, per repo, the lanes whose requests need it
(format 66):

```json
POST /v1/work/verification
{ "source": "github", "repo": "GetFelix/felix",
  "revert": { "lanes": ["medium", "high"] },
  "mutation": { "check": "kbl-mutation", "lanes": ["high"] } }
```

It writes `verification_set`; the latest for a repo replaces the earlier, and
one with neither part removes it. `lanes` left out is medium and high for
`revert` and high for `mutation`. For a root whose lane is listed under
`revert`, `merge_ready` also needs every decision that claimed to prove the fix
to be verified, and a `fix` root needs at least one verified decision. The
decisions of every item under the root count, except those of attempts a person
closed and of items dismissed, rejected or cancelled. The latest decision on a
test stands, so an agent that renamed or dropped a test withdraws its claim
with one that says `failed_without_fix: false`. Without the setting nothing
changes. What is missing or failed shows in the panel.

CI runs at most 8 names. A tree with more proven claims than that, or a claim
on a name CI does not run (over 188 bytes, starting with `-` or holding `$`),
stays unverified until the claim is withdrawn or a person changes the
setting.

**Mutation score.** The repo runs a mutation tool over its changed lines, and
`kbl-tool mutation-gate --min 0.6 --report <file>` exits 1 when the share of
mutants caught is below the minimum. It reads cargo-mutants'
`outcomes.json`, a Stryker JSON report, mutmut's `mutmut-cicd-stats.json` and
PIT's `mutations.xml`, and refuses a run that did not finish.
[kbl-mutation.github.yml](ci/kbl-mutation.github.yml) is one such job. The
check it reports is the one `mutation.check` names; for a listed lane it must
be `passed` in the evidence. Where branch protection names required checks,
add this one to them, or ingest does not record it. The score stays in the
job's summary.

**Limits.** The job runs the request's code, so it gets no tracker token and no
secrets. A verified check shows that the test depends on the change, not that
it is a good test: a test can detect the revert, for example by reading the
source file. A build error counts as failing, and it may come from another
file: a test that has nothing to do with the change passes if something else in
the build needs it. Any check of that name counts, so keep a push credential that can
write commit statuses away from agents. The mutation tool and its own
configuration come from the request.

### Risk lanes

From format 38 a person can sort a repo's agent pull requests into a low,
medium or high lane by the paths they change and the labels they carry. It
is shadow only: the fold records what a lane-based auto-merge would have
done, and nothing acts on it. `merge_ready`, claims, reviews and arming work
exactly as without lanes.

- **Set by a person.** `POST /v1/work/lanes {source, repo, rules, default?}`
  writes `lanes_set`, one record per repo that replaces the last. Each rule is
  `{paths?, labels?, elements?, lane}` (`elements` from format 61, see
  [structural changes](#structural-changes)): up to 20 globs of at most 200 bytes and 10
  labels, at most 50 rules, at most 500 repos. A glob is anchored at the repo
  root, `*` and `?` stay within one path segment, `**` spans segments, and a
  trailing `/` names everything under a directory; matching is exact on
  bytes. Labels match without regard to ASCII case. A rule with neither, a
  glob that names no path, or a `default` with no rules is `bad_lane`. An
  empty list removes the repo's rules.
- **The highest lane wins.** A request's lane is the highest any of its paths
  or labels reaches. A path no rule matches takes the repo's `default`, which
  is `high` unless set, so a repo with no rules is high throughout. A path
  matched by several rules takes the highest of them. A label can only raise
  the lane, never lower it below what the paths give.
- **CI files are always high.** `.github/workflows/`, `.github/actions/`,
  `.gitlab-ci.yml`, `.circleci/`, `.buildkite/`, `azure-pipelines.yml` and
  `Jenkinsfile` are high whatever a rule says, since a change there can
  change what the checks prove.
- **What ingest reads.** For an open request, ingest writes `pr_changes` with
  the paths and labels of its head: GitHub's pull request files (both names
  of a rename) and labels, and GitLab's merge request diffs and labels. Paths
  are normalised as for [files that overlap](#files-that-overlap). It keeps
  at most 300 paths of 400 bytes and 32 labels; a request with more, or one
  whose listing stops short, is recorded `truncated` and is high. It lists
  again only when the head or the labels move. Only the tracker writes the
  record.
- **The head it is for.** The lane stands on the head CI's evidence is on.
  No changes, or changes read on another head, make it high until ingest
  reads the new one.
- **What it shows.** The item read gives a root with a request its `lane`:
  the lane, `why` (`rule` with the rule's index and the path or label,
  `default`, `built_in`, `no_changes` or `truncated`), the head, the rules'
  version and `would_merge`, true when the lane is low and the request is
  `merge_ready`. When the request merges, the root keeps that view as
  `lane_at_merge`.
- **Metrics.** `GET /v1/work/metrics/lanes?days=` counts, per lane, the
  requests merged in the window, those a low-lane auto-merge would have
  taken, and the open ones, and lists the open roots with their lanes and the
  repos' rules. From format 53 it also counts, of the merged ones, those
  [deployed](#deploys-and-reverts), those an environment rolled back and
  those a later request reverted. It also carries the
  [baselines](#baselines).
- **Disagreement.** A merged root disagreed with its lane when something on
  its request or after its merge showed the lane misjudged it, read from the
  log with no record written for the purpose: a review finding sent back as
  a `fix` (`review_fix`), a holdout scenario that failed (`holdout_failed`),
  a person's send-back for changes, counted from format 55
  (`changes_requested`), a red default branch with the root's merge as the
  only one since green (`broke_main`), a rollback (`rolled_back`), a
  revert (`reverted`) and, from format 60, an [incident](#incidents) a
  person named it the cause of (`incident`). The first three show a reviewer caught something on a
  change the rules called safe; with auto-merge that catch would not happen.
  Per lane, `disagreed` counts the merged roots with any signal (once each)
  and each signal on its own, and `would_merge_disagreed` the disagreeing
  roots a lane-based merge would have taken. `stats.disagreed` lists the
  window's disagreeing merges, newest first, at most 50, with their signals.
  A later fix that only touches the same files is not counted.
- **The gate.** `stats.gates` gives each repo with rules a gate for a
  lane-based merge: `shadow`, the low-lane merges under the current rules
  that a lane-based merge would have taken, whatever the window; `disagreed`
  among them, with up to 20 of those roots, newest first; `needed`, 30; and
  `open`, true when `shadow` reaches `needed` with none disagreeing. New
  rules are a new `version`, so the count starts again: the earlier merges
  were sorted by other rules. Nothing reads the gate yet; a low-lane
  auto-merge will be offered only for a repo whose gate is open.

| Record | Written by | Holds |
| --- | --- | --- |
| `lanes_set` | A person | A repo's rules and default lane. Format 38 |
| `pr_changes` | The tracker, for ingest | One request's head, its paths and labels, and `truncated`. Format 38 |

#### Structural changes

From format 61 a change to a repo's structure is a person's decision, and
never part of an automatic merge. A worker updates `architecture/` in the
same request as the code, so without this every request could add one
reasonable-looking link and nobody would have decided that one component
depends on another.

- **The request's own delta.** When a request's changes touch
  `architecture/`, or the list is cut, ingest sends the architecture files at
  its head to `POST /v1/ingest/architecture/request {repo, pr, head, base,
  files, base_files?}`, where `base` is the merge base. The tracker parses
  them and takes the base tree from the repo's
  [history](#architecture-history) or its stored tree when either is at
  `base`; otherwise it answers `need_base` and ingest sends the base files
  too. It writes `pr_architecture` with what the request does to the
  structure, bound to `head` as `pr_changes` is: a read on another head
  counts for nothing. Ingest sends once per request and head, after it
  writes the head's `pr_changes`, and takes the merge base from GitHub's
  compare of the request's base branch with its head. A merge base it cannot
  get, or a read cut short by the poll's budget, is tried again next poll.
  A log below 61 refuses the record, so ingest tries one request a poll
  until the raise.
- **What counts.** Each end of every added or removed `uses` is lifted to
  its component, or its container when it is in none, as the map lifts
  links. A link that lifts to two different parts, neither inside the other,
  is a link between components. A change is structural when it adds such a
  link, adds, removes or moves a component or container, or its delta was
  cut. A removed link is shown and never held: less coupling is the
  direction wanted. A link inside one component lifts to nothing.
- **Lanes.** A structural request is `high` with `why.by` `structure` and the
  first link or part in `why.element`. A lane rule may also name
  `elements`, up to 20 globs over full element ids with `/` between levels
  (`core/work-fold/**`): a request that adds, removes, moves or edits a
  matching element is `high` with `by` `element`, whatever the rule's lane.
  The globs live in the rules, not in the YAML, so an agent cannot drop the
  mark in the request that changes the element. A request that changed
  `architecture/` with no read on its head yet, or whose changes were cut, is
  `high` with `by` `no_changes`. None of these is ever `would_merge`, covered
  or not.
- **A person covers the links.** `merge_ready` stays false while any link
  the request adds between components is uncovered, or while its structure
  is unknown on its head. A person covers links with `POST /v1/work/structure
  {item, edges: [{from, to}], why}` (`structure_approved`, at most 20 links
  and 1000 bytes of reason): it names links by their lifted ids, not a head,
  so a later push that adds no other link stays covered. A root that would
  be merge-ready but for its structure waits in Needs you as
  `structure_ruling`.
- **A ruling covers links too.** When the root is a feature, a current
  ruling of it that names a link in `edges` covers that link. `edges` (at
  most 20, each two different ids, none twice) goes on the ruling commit,
  supersede, propose and accept routes and on `ruling_committed` and
  `ruling_proposed`; an accept carries the proposal's unless it sends its
  own, and a supersede does not carry the old ruling's. A superseded ruling
  covers nothing, so a request it covered is held again. An agent proposes
  with `work_propose_ruling`'s `edges`; only a person's commit or accept
  makes it a ruling, and an upstream comment's proposal names none. Today
  ingest follows requests on imported roots, which a feature's own root is
  only when a person links a request to it, so `structure_approved` is the
  cover most requests get.
- **What shows.** The item read gives `structure: {head, unknown, edges:
  [{from, to, covered, ruling?}], edges_removed, parts, named, elements}`,
  where `ruling` is the number of the ruling that covers the link. The
  item panel lists these links with what covers each; a person ticks the
  uncovered ones, says why, and approves them, or rules on them when the
  item is a feature. The Architecture map draws the links open requests add
  that nobody has covered as dashed lines marked "needs a ruling", between
  the boxes that hold their ends, and lists every one below the map.

| Record | Written by | Holds |
| --- | --- | --- |
| `pr_architecture` | The tracker, for ingest | One request's head and base, and the links, parts and elements it changes. Format 61 |
| `structure_approved` | A person | A root, the links between components it approves, and why. Format 61 |
| `ruling_committed`, `ruling_proposed` with `edges` | A person (an agent may propose) | The links between components a ruling decides. Format 61 |


#### Baselines

A lane-based merge is held against what happened to merges before it. The
lane metrics carry `baselines`, read from the log with no record written for
the purpose, over the merges in the window, each counted `?within=` days
after it merged (default 14, from 1 to 90):

- **Settled.** A merge counts once its days have passed by the window's
  end; one too recent to say is counted as `pending` and in nothing else, so
  yesterday's merge does not read as one nobody reworked.
- **Reverted.** Of the settled merges, those a later request reverted within
  the days ([deploys and reverts](#deploys-and-reverts)).
- **Reworked.** Of the settled merges, those a later merge in the same repo
  changed again within the days: its request touched one of the same paths
  ingest recorded on the earlier request's head. That is a first
  approximation: a rework in other files is missed, and a follow-up that
  only touched the same file for another reason counts.
- **Per lane and per station.** `baselines.lanes` counts by the lane each
  merge had; `baselines.stations` by the kind of work that made the merged
  root (`fix`, `architecture`, `retro`, `fix_main` and the like), for the
  kinds with a merge in the window. `baselines.reworked` lists up to 50
  reworked merges, newest first, with the merge that reworked it, how long
  after, and up to 5 shared paths.

The Metrics page shows both as counts out of the settled merges. Nothing
gates on them yet; they are what a later gate or retro reads.
### Replaying a policy

A change to a repo's lane rules can be judged against its past before a
person sets it. `kbl-tool work replay --repo github:owner/name --lanes
lanes.json` reads `work.events` (or `--backup FILE`, a `work export` file,
with no network), folds it once as it is and once with the candidate in
force for the whole window, and prints the difference. It writes nothing.

- **The candidate.** `lanes.json` takes the body of `POST /v1/work/lanes`
  (`source` and `repo` may be left out). Rules the fold would refuse are
  refused with its reason (`bad_lane`, `too_long`, `limit_reached`), so a
  replay never judges rules that could not be set; an empty list is refused
  too, since it replays nothing.
- **Why two folds are enough.** Lane rules are read on every read of a
  root's lane and nowhere else: `merge_ready`, claims and reviews do not
  read them. So the second fold differs only in each root's lane,
  `lane_at_merge`, and what reads those: the gate, the auto-merges due and
  the baselines.
- **The window.** Merges in the last `--days` (default 90, 1 to 366) up to
  `--to-ms`, or the repo's last `--last` merged roots (1 to 2000).
- **What it prints.** For the rules in force and for the candidate: how many
  merged requests a lane-based merge would have taken, and of those how many
  were later reverted, rolled back, or had any
  [disagreement](#risk-lanes) signal. Then every merged root in the window
  whose lane or would-merge differs, newest first, and every open root whose
  lane differs now, at most 500 rows each with the counts whole. `--gate`
  adds the repo's [gate](#auto-merge) under the candidate. `--format json`
  prints all of it as JSON.
- **After auto-merge.** Once a lane-based merge acted in the window, the
  past is no longer a pure counterfactual: a merge happened or did not. The
  report gives the date it started from, and its counts from then say only
  which of the merges that happened the candidate would have taken. When
  the two folds refuse a different number of records (an auto-merge the
  candidate would not have allowed), it says so.

**Review checks.** `--review-checks checks.json` takes the body of
`POST /v1/work/review-checks`, refused with the fold's reason
(`bad_review_check`, `too_long`, `limit_reached`) when the route would
refuse it. Checks open review items, so a second fold would open reviews
nobody worked; instead the real fold is stepped, and at each `pr_changes` in
the window the candidate's checks are matched against the request's changed
paths with the same matching the fold opens check reviews by (truncated
changes match every check). Per check name the report lists the requests
the candidate would have reviewed that no check of that name did (added),
and the requests a check of that name reviewed that the candidate would not
have, with the fix items those reviews raised (dropped): "dropping
`migrations` would have lost 3 fix findings". It compares by name, so a
check renamed in the candidate reads as one dropped and one added. It does
not apply the per-request caps or wait for a final review's tier, so it
says what the checks match, not whether a review would have opened by a
given time.

**Triage policy.** `--triage-policy policy.json` takes the file
`KBL_TRIAGE_POLICY_FILE` names ([accepting routine triage by
policy](#accepting-routine-triage-by-policy)), refused with the tracker's own
reason when it would not start with it; an empty policy is refused too.
`--repo` is optional here: without it every repo's roots count. The policy
only accepts what the fold already lets a policy accept, so the real fold is
stepped and after each record its root is asked what the tracker's sweep
asks: does `policy_blocker` free it, and does a candidate rule match. The
first yes in the window (`--days`; `--last` counts merges and is refused) is
when the candidate would have accepted it, and the log after it says what
happened:

- **The policy in force accepted it too**, and whether a person then took
  that back (`admission_undone`).
- **A person accepted it later**, how much later, and whether at another
  tier than triage chose. The report gives the median wait the candidate
  would have saved.
- **A person closed it unaccepted**: the candidate would have sent to work
  something a person rejected or dismissed. These rows come first.
- **It still waits.**

It also lists the acceptances the policy in force made that the candidate
would have left for a person. From a candidate's acceptance on the log is
not a counterfactual: work that would have started did not, so it says how
the candidate's answer compares with a person's, not what the work would
have cost. A log that never reached format 25 has no triage answer a policy
may read, and the report says so.

### Auto-merge

From [format 57](upgrades.md#formats) a repo's low-lane requests can merge
without a person, once the shadow numbers say the lane rules are right.

- **Turned on through the gate.** A person writes `auto_merge_set` with
  `POST /v1/work/auto-merge {source, repo, on}`. On is refused as
  `gate_closed` unless the repo's [gate](#risk-lanes) is open: 30 low-lane
  merges under the current rules that a lane-based merge would have taken,
  none of them disagreeing. Off by default, per repo, and off at any time.
- **What is due.** A root is due when it is open with its request open, its
  lane is low and it is `merge_ready` on the head the lane read, its repo has
  auto-merge on under the lane rules it was turned on under, and its line is
  not [stopped](#stopping-the-line). New lane rules stop merges until a person
  turns auto-merge on again under them. The lane metrics read lists the due
  roots with their request and head.
- **The tracker records the merge.** Before it asks the forge to merge, the
  tracker writes `auto_merge_started {item, pr, head}`. The fold takes it only
  for a root that is due at that request and head (`not_due_to_merge`
  otherwise), once per head (`duplicate`), and from the tracker alone. The
  merge itself is the forge's, for that exact head, so a push after the
  record cannot merge in its place. A root whose request merged at the head
  it recorded is auto-merged.
- **Who merges.** The GitHub worker, only when its config sets `merge_due`
  ([ingest setup](ingest-setup.md#merging-what-auto-merge-says-is-due)). The
  roots it reads carry `auto_merge {pr, head, started}` while a lane-based
  merge would merge them. Each poll it takes up to 3, writes
  `auto_merge_started` unless `started` says it is on the log already, and
  asks GitHub to squash-merge that head only once the tracker took the
  record. A merge GitHub refused is asked again on the next poll while the
  root is still due on that head.
- **The kill switch.** A `reverted` or `rolled_back` on an auto-merged root,
  a person naming it the cause of an [incident](#incidents) (format 60),
  or a red default branch whose only suspect it is, turns the repo's
  auto-merge off with the trip (`tripped`: when, the root and why) and
  [stops the repo's line](#stopping-the-line) with cause `kill_switch`. Both
  happen while the fold applies the record that showed it, so a replay gives
  the same trip. The disagreement also shuts the gate, so turning auto-merge
  on again waits for 30 clean merges under the rules, or new rules.
- **Where it shows.** The Metrics page shows, beside each repo's gate line,
  whether auto-merge is on and why it last turned itself off, with a switch
  that turns it on only through an open gate.

| Record | Written by | Holds |
| --- | --- | --- |
| `auto_merge_set` | A person | The repo and `on`. Format 57 |
| `auto_merge_started` | The tracker | The root, its request and the head being merged. Format 57 |

### Deploys and reverts

From format 53 a merged root records what happened to its merge after it
merged, so a lane's rollback and revert rates can be read beside its merge
counts.

- **Deployed.** `{"kind": "deployed", "item": ..., "env": "production", "sha": ...}`
  says a deployment to `env` at commit `sha` carries the root's merge. The
  environment is 1 to 64 bytes of letters, digits and `-_./`, starting with a
  letter or digit; the commit is 40 lowercase hex digits. A root keeps one
  entry per environment, at most 8. A second `deployed` for an environment
  that still carries the merge is refused as `duplicate`.
- **Rolled back.** `{"kind": "rolled_back", "item": ..., "env": ..., "sha": ...}`
  says `env` went back to `sha`, a commit without the merge. It needs a
  deploy to that environment (`unknown_entry` otherwise), is refused as
  `no_change` when the environment is already rolled back and as
  `bad_deploy` when `sha` is the deployed commit itself. A later `deployed`
  to the same environment replaces the entry; the root's `rollbacks` count
  keeps the rollback.
- **Reverted.** `{"kind": "reverted", "item": ..., "pr": ...}` names the
  request that merged and undid the root's request. It is recorded once
  (`duplicate` after that) and never names the root's own request
  (`no_change`).
- **Who writes them.** A person, through `POST /v1/work/records`, or ingest
  for a root whose reported request it saw merged (`not_merged` otherwise);
  the pull request worker may write them on a root from any source, as it
  does `pr_status`. The fold refuses all three from an agent and for an item
  not closed as merged (`not_merged`), and refuses a bad environment or
  commit as `bad_deploy`. Nothing in them is redacted: an environment name, a
  commit and a request reference.
- **What it shows.** The item read gives the root's `deploys` (each with
  `env`, `sha`, the record's offset and time, and `rolled_back` once it is),
  `rollbacks` and `reverted`. [Lane metrics](#risk-lanes) count, per lane,
  the merged roots deployed, rolled back and reverted in the window, by the
  time they merged. Nothing acts on these counts yet: they are the evidence a
  low-lane auto-merge's kill switch would read.

| Record | Written by | Holds |
| --- | --- | --- |
| `deployed` | A person, or ingest | A merged root, an environment and the deployed commit. Format 53 |
| `rolled_back` | A person, or ingest | A merged root, an environment and the commit it went back to. Format 53 |
| `reverted` | A person, or ingest | A merged root and the request that reverted it. Format 53 |

### Incidents

From format 60 an incident or alert goes on the log, and a person can name
the merged roots that caused it. Deploys say where a merge went; an incident
says something went wrong there.

- **Recording one.** `{"kind": "incident", "source": "manual", "id": ...,
  "env": "production", "repos": [{source, repo}], "started_ms": ...}` with
  an optional `resolved_ms`, `url` and `title`, through
  `POST /v1/work/records` by a person, or by ingest from an incident source
  ([PagerDuty](ingest-setup.md#incidents-from-pagerduty)). Ingest may write
  only a `pagerduty` or `github` one; `manual` is a person's.
  `source` is `pagerduty`, `github` or `manual`, and `id` is the source's own
  reference (1 to 200 bytes, unique per source). `env` is checked as a
  deploy's is (`bad_deploy`). `repos` lists 1 to 8 repos it may concern, none
  twice. A start of zero, a resolution before the start, a `url` that is not
  https and a control character are refused as `bad_incident`. A `title`
  (at most 200 bytes) is redacted like a note. An agent's is refused
  (`actor_not_allowed`): the evidence may be about its own work.
- **The same incident again.** A second `incident` with the same source and
  id changes only `resolved_ms`; with the same resolution it is `no_change`,
  so a source polled again writes nothing new.
- **Suspects.** For each incident the fold works out, on every read, the
  merged roots of its repos whose merge was deployed to `env` in the window
  before it started (`started_ms` minus the repo's window, through
  `started_ms`) and was not rolled back before it started. The window is 72
  hours unless a person set the repo's own, 1 to 720, with
  `POST /v1/work/incidents/settings {source, repo, window_hours}`
  (`incident_settings_set`). Suspects are newest deploy first, at most 20,
  and `left_out` counts the rest. Nothing stores them, so a deploy recorded
  after the incident still joins. They are ordered by deploy time only:
  there is no score, and no agent or model is named. A suspect whose merge an
  [architecture change](#architecture-history) names gives that change's
  offset and counts (`architecture.at`); its elements are the change's delta,
  read with `POST /v1/work/code/architecture/history` and `at`.
- **Attribution.** `{"kind": "incident_attributed", "source": ..., "id": ...,
  "roots": [...]}`, by a person only, names 0 to 8 merged roots of the
  incident's repos as its cause; an empty list says none of them. A later
  one replaces the earlier, and the same list again is `no_change`. A root
  not merged is `not_merged`, a child `not_a_root`, one outside the
  incident's repos `bad_incident`, and an unknown incident `unknown_entry`.
- **What it shows.** `GET /v1/work/incidents?days=&env=&open=` lists the
  incidents that started in the last `days` days (default 30, 1 to 366),
  newest first, at most 100 with `count` whole, each with its `suspects` and
  `attributed`. A root a person named carries `incidents` on its item read.
  [Lane metrics](#risk-lanes) count it as `escaped`, beside the lane's
  rollbacks and reverts, and as the `incident` disagreement, which shuts the
  lane gate. On an auto-merged root it trips the
  [kill switch](#auto-merge).
- **In the app.** Metrics lists the incidents the log holds, newest first,
  each with its suspects as boxes to tick: **Confirm cause** names the ticked
  roots and **None of these** sends the empty list. The suspects come from the
  page's own fold of the log, as the tracker would give them. An incident
  that started over a day ago with no cause named shows above Needs you, with
  the way to Metrics. A root a person named lists its incidents on its panel
  under **Caused incidents**, and the lanes table gains an **Escaped** column.
- **Bounds.** The fold keeps the latest 500 incidents by when they were first
  recorded; an older one leaves the fold, with its attribution, and stays on
  the log. A root is named the cause of at most 16.

| Record | Written by | Holds |
| --- | --- | --- |
| `incident` | A person, or ingest | Source, reference, environment, repos, start, and an optional resolution, link and title. Format 60 |
| `incident_attributed` | A person | An incident and the merged roots that caused it, or none. Format 60 |
| `incident_settings_set` | A person | A repo and its suspect window in hours. Format 60 |

### Retro

From format 40 the fold watches each repo's failures and, once enough of
them pile up, opens a `retro` item whose agent looks for the shared cause and
proposes one change to the repo's rules or procedures. A person decides; no
agent changes rules.

- **Signals.** Each of these, on an item whose root targets the repo, counts
  once: an attempt an agent released as `failed` or gave up, an attempt a
  person closed or sent back with changes requested; a `rework` item; a
  summary a person marked not accurate; a review finding that asks for a fix
  or defers work, counted on the reviewed root; check evidence where a CI
  check that the repo's [standing rules](#standing-rules) map from a command
  failed; and an operation the tracker refused and logged. Findings count by
  kind: only the largest group of findings of one severity adds to the
  count, so a review of many small notes does not open a retro alone.
  Failures of a retro item, or of a verify review, are never signals.
- **Review comments (format 63).** What people with write access say on an
  agent's request counts too. Ingest writes the comments it reads as
  `review_comments` on the root (1 to 20 a record: the comment's id, its file
  and line, its body redacted and cut to 2 KiB, and its time, never who
  wrote it), and a person's `POST /v1/work/note` with `input:
  "review_comment"` and a `file` counts the same way. Each comment is a
  signal in a group: `check:<name>` for the first of the repo's [review
  checks](#review-checks) whose globs match its file, else `path:` and the
  file's first two directories (`path:.` at the top, `path:-` with no file).
  Like findings, only the largest group adds to the count, and that group
  also opens a retro on its own once it reaches 5, or `comments` (1 to 50)
  in `POST /v1/work/retro`. The same comment id counts once, and a comment
  that comes while the repo's retro is open never counts.
  On GitHub, ingest reads them each time an open request of ours changes
  (its head, or GitHub's change time): the bodies of reviews that asked for
  changes or commented, and the newest 100 inline comments, at most
  `review_comment_reads_per_poll` listings a poll (default 20). A thread of
  replies counts once. Only people GitHub lists as owner, member or
  collaborator count; the request's author, bots and ingest's own logins do
  not. A comment's file goes on the record only when it is already plain.
  Ingest remembers the last 500 ids it sent for a request, and a log below
  format 63 is asked again next poll.
- **The threshold.** A repo opens a retro when its count reaches 5, or the
  threshold a person set with `POST /v1/work/retro {source, repo, threshold?,
  comments?, off?}` (`retro_set`, 1 to 50; `bad_retro` otherwise). `off: true` drops the
  repo's signals and opens nothing until it is turned on again. A lower
  threshold the count already meets opens the retro at once. Settings match
  the repo exactly, like rules.
- **One at a time.** A repo has at most one open retro, and the team at most
  20. While a repo's retro is open its new signals are not counted; once it
  closes, the count starts again from the record after the close, so the next
  retro sees only later failures. A repo keeps its last 100 signals, and at
  most 500 repos keep settings or signals.
- **The item.** The retro is an accepted root at the lowest tier with its own
  budget, ready at once. Its claim reply carries `retro`: the repo, the
  signals (kind, item, attempt, offset), the count and the threshold. Its
  context has one entry per signal, `signal_001` and on, each pointing at the
  signal's record, so `work_context` reads back what was said: a release or
  give-up reason, a finding's title and scenario, the failed checks, a
  refusal's reason, the review comments of a `review_comments` record, each
  after its file and line. Nothing else is widened: the retro's holder reads no
  other root's context, no holdout scenario, and no item it does not hold.
- **The proposal.** The holder calls `work_retro_propose` once, with one
  change, `why` (at most 2 KiB) and the offsets of the signals it rests on,
  each one the item lists: `{kind: "rules", text}` replaces the repo's rules
  text (at most 8 KiB), `{kind: "check", command, ci?}` adds a rules check
  and, with `ci`, the CI check that runs it, and `{kind: "procedure",
  procedure, text}` names a `kbl-` procedure and the edit to it. From format
  63, `{kind: "review_check", name, paths, text, tier?}` proposes a review
  check, under the same bounds as a person's. A retro review comments opened
  is titled for its group, which its `retro` names as `group`. A retro
  whose signals share no cause finishes with no proposal and closes.
- **A person decides.** A retro finished with a proposal waits in review.
  `POST /v1/work/retro/accept {item}` (`retro_accepted`) makes a rules or
  check change the repo's rules at that record, keeping the other parts, so
  every claim after it carries the new version; a rules text proposal whose
  repo text moved since it was made is refused as `stale_proposal`. An
  accepted review check joins the repo's [review checks](#review-checks) at
  that record, so the next request whose paths it matches gets a check
  review; a name the repo took meanwhile is `stale_proposal`, and a repo with
  16 checks is `limit_reached`. An accepted procedure edit is recorded, and
  the person makes the change in the repo. `POST /v1/work/retro/reject {item, reason?}` (`retro_rejected`)
  turns it down. Either closes the retro. Only a person decides, and not while
  an agent holds the item (`not_ready`).
- **In the app.** A retro's item panel has a **Retro** block: what opened it
  (the count against the threshold, and the review comments' concern), what
  its signals said from `GET /v1/work/items/{item}/retro`, with each review
  comment quoted under its file and line and linked to where it was said on
  GitHub, and the proposed change as it would apply. While no agent holds
  it, **Accept change** and **Reject** (with an optional reason) decide it.

| Record | Written by | Holds |
| --- | --- | --- |
| `retro_set` | A person | A repo's threshold, or `off`. Format 40 |
| `retro_proposed` | The retro's holder | The change, why and the signals it rests on. Format 40 |
| `retro_accepted` | A person | The retro whose proposal becomes the repo's rules, or is recorded. Format 40 |
| `retro_rejected` | A person | The retro and an optional reason. Format 40 |
| `review_comments` | The tracker, for ingest | A root, its request and 1 to 20 comments with id, file, line, body and time; no author. Format 63 |

### Architecture station

A repo's [architecture files](architecture.md) are kept up in the same pull
requests that change the code, but code moves on without them: a repo starts
with none, and a part grows past what its file says. From format 54 a station
opens an `architecture` item when the files need more than that, and its agent
brings them in line in a pull request a person reviews.

- **A first draft.** When ingest reads a repo's default branch and finds no
  `.yaml` file under `architecture/` (a missing directory, or one that holds
  only a README), it writes `architecture_requested` with reason `missing`
  and the head. The fold opens one draft a repo, ever: once it has, a repo
  still with no files waits for a sweep or a person. Its holder runs
  `kbl-tool arch draft` on a call graph of the checkout, which prints one
  container per top-level code directory and a `uses` for each pair that
  calls each other, with the count and one call, then says what each part is
  for and splits the large ones.
- **A sweep.** Each time ingest sees the head move on a repo with files, it
  writes `architecture_requested` with reason `sweep` and the head. The fold
  opens a pass when the head is not the one the last pass opened for and the
  repo's interval has run out since the last pass opened: 7 days, or what a
  person set with `POST /v1/work/architecture/settings {source, repo,
  every_days?, off?}` (`architecture_set`, 1 to 90; `bad_architecture`
  otherwise). A repo with no pass behind it has no last pass to count from,
  so the first sweep ask only starts its clock (the scope's `first_seen_ms`)
  and opens nothing: a sweep falls due one interval after that, and raising
  the format does not open a pass in every repo at once. Too soon is refused
  as `not_due`, and ingest forgets it. Its
  holder runs `kbl-tool arch check` and `kbl-tool arch calls` and fixes what
  they name, or finishes with no pull request when nothing drifted. Only a
  checkout can run those two, so the station opens on time and change and
  the holder judges the drift.
- **Drift rose.** From format 62 the tracker counts each repo's
  [drift](architecture.md#drift) itself. When a pass closes, the scope keeps
  the repo's drift at that moment (`swept`: links with no `uses` plus files
  no part describes, in total and per part). An `architecture_drift` whose
  total is above that opens a pass with reason `drift` even before the
  interval runs out, at most one a repo a day (`drift_opened_ms`), and never
  while one is open, with the station off or with the team's 20 open. The
  pass's `architecture` names the parts whose count rose in `rose`. No record
  may ask for one: the fold opens it from the tracker's count alone. A repo
  whose passes all closed before its first drift has no measure yet, so its
  next pass sets one.
- **A person asks.** `POST /v1/work/architecture {source, repo}` writes
  `architecture_requested` with reason `asked`, which opens a review at
  once, one tier above the station's own passes, even with the station off.
  The Architecture page's Review button sends it.
- **Off.** `off: true` stops ingest's drafts and sweeps for the repo; a
  person's ask still opens one. Settings match the repo exactly.
- **One at a time.** A repo has at most one open pass, and the team at most
  20 (`limit_reached`); another request while one is open is `duplicate`. At
  most 500 repos keep station settings. Ingest asks only for a repo of its own
  source that some item of the team's is in (`not_wanted`, `wrong_source`).
  Ingest drops these answers and `duplicate`, `not_due`, `station_off`,
  `limit_reached` and `format` without a log line; any other refusal is
  logged.
- **The item.** An accepted root at the lowest tier, with its own budget,
  ready at once, titled for what it does. Its claim reply carries
  `architecture`: the repo, the reason and the head. The `kbl-architecture`
  procedure says what done means: one pull request that touches only
  `architecture/` and keeps `arch check` passing, or none. When it closes,
  the next pass can open.

The single-repo read of `POST /v1/work/code/architecture` carries `station`:
the source, `every_days`, `off`, the pass open now and the last one (item,
title, reason, whether closed), the head the last pass opened for and
`next_sweep_ms` (one interval after the last pass opened or the first sweep
ask), or null where the station never ran.

| Record | Written by | Holds |
| --- | --- | --- |
| `architecture_requested` | Ingest (`missing`, `sweep`), a person (`asked`) | The repo, the reason and, from ingest, the head it read. Format 54 |
| `architecture_set` | A person | A repo's sweep interval in days, or `off`. Format 54 |

### Architecture history

The tracker keeps one tree per repo, the last read
([where the map reads them](architecture.md#where-the-map-reads-them)). From
format 58 each read whose tree differs from the one before also goes on the
log, so a person can see how the map moved and which merges moved it.

- **The record.** When ingest sends a repo's files and the parsed tree's
  digest is not the one the repo's history ends at, the tracker compares the
  two trees and writes `architecture_changed`: the repo, the commit read,
  the digest it starts from and the one it ends at, and a delta. The delta
  lists the elements added (id, kind, path), removed and edited (by id),
  the ones moved (an element whose id changed while its kind, key and path
  stayed, or a declared kind's symbol stayed), and the `uses` links added
  and removed, with a count of each. Text (`about`, `signature`, `symbol`)
  stays in the stored tree; an edit names only the id. Past 2,000 entries
  the lists stop, the counts stay whole and `truncated` says so.
- **From nothing.** A repo's first record starts from no tree and lists every
  element as added. Files that declare nothing end the history at no tree,
  and a repo that never had a tree gets no record. When the tree the history
  ends at is gone from the team cache, the tracker compares against nothing
  and the reply to ingest says `rebased`.
- **In order.** The fold takes a record only from the tracker
  (`actor_not_allowed`), only when it starts from the digest the history
  ends at (`stale_tree`), and refuses one that ends there too (`duplicate`).
  A commit is 40 lowercase hex digits (`bad_architecture`). At most 64 repos
  keep a history.
- **The merges it carries.** The fold names, on each change after the first,
  the roots merged in the repo after the change before it, up to 50. That is
  a window, not proof: a change with none came from a push no root made, and
  ingest reads a repo two at a time a poll, so one read can carry several
  merges.
- **What is kept.** The fold keeps a repo's last 200 changes, with their
  counts, commit, time, digest and roots, and the count of all of them. The
  full delta stays on the log and is read back by offset.
- **Best effort.** The tree is stored before the record is written, and a
  record the fold refuses is logged and named in ingest's reply (`history`:
  `recorded`, `unchanged`, `rebased`, `stale`, `refused`, `unavailable`, or
  `off` below 58). The next read starts from wherever the history ends.

The single-repo read of `POST /v1/work/code/architecture` carries `history`:
the count of changes and the last one, or null. `POST
/v1/work/code/architecture/history {repo, before?, limit?}` answers the
repo's kept changes newest first, `limit` of them (default 20, at most 100)
with an offset below `before`, and `more` when older ones are kept. With
`{repo, at}` it answers the one change at that offset and its delta, read
back from the log (`no_such_change`). Any person of the team may read both.

#### Backfill from git

A repo's history starts at the first read after the raise unless a person
sends the commits before it. From format 59, `kbl-tool arch history --source
github --repo owner/name` in a checkout reads the first-parent history of the
branch it is on (`--until`, default `HEAD`) for commits that touched
`architecture/`, reads the `.yaml` and `.yml` files at each commit with git,
as ingest would read them at that head, and sends them oldest first to
`POST /v1/work/architecture/backfill {source, repo, commits: [{commit,
committed_ms, files: [{path, text}]}]}` with a person's token, 50 commits or
8 MiB of text a call. `--since <commit>` starts after a commit, and
`--dry-run` prints each commit's files and elements and sends nothing.

The tracker takes the same files and bounds as from ingest, parses each
commit's files, stores the tree and writes `architecture_changed` with
`backfill` and the commit's time, as the person, for each commit whose tree
differs from the last; a commit with no files before the first and one that
changed nothing are counted as `unchanged`. The fold takes a backfill only
from a person and a live change only from the tracker
(`actor_not_allowed`), and a backfill only until the repo's first change from
ingest's reads (`history_started`), so the history's order is commit order.
Commits up to the last one the history holds are skipped (`already`), and the
tool asks where the history ends before it sends, so a run sent again picks
up after it. A refused commit stops the call; the reply names it in
`stopped_at`, and the ones before it stay. Backfilled changes name no merged
roots. Run it before ingest's first read of the repo after the raise; the
first live change then starts from the backfilled tree.

| Record | Written by | Holds |
| --- | --- | --- |
| `architecture_changed` | The tracker; a person, for a backfill | The repo, the commit read, the digests it starts from and ends at, and the delta. Format 58. From format 59 a backfill's also has `backfill` and `committed_ms` |

### The architecture slice

An agent that claims work in a repo with an [architecture map](architecture.md)
is handed the part of the map its work is in, so it does not have to read
`architecture/` to learn which parts it is changing, what they are for and
what depends on them.

- **Where.** The tracker places the item as the map does
  ([where work fits](architecture.md#where-work-fits)): its `files` entry
  and its code links, on the tree ingest last read for the item's repo.
- **What.** `work_context` answers `architecture` with the `repo`, the
  `commit` the tree was read at, `forge` (the source), `source: "repo"`,
  the `spots`, and `elements` nearest first by `role`: each spot with its
  `about`, `path`, `signature`, `trail` (the ids from the system down), its
  own `uses` and `used_by`, and `lifted`, its links as the map draws them at
  that element; then each spot's parent, its declared parts (types,
  methods and the like, with signatures), and the elements one `uses` link
  away in either direction, with name, kind and `about` only. An item that
  lands nowhere gets `unplaced` with why (`undeclared` or `outside`) and the
  paths that missed.
- **Bounds.** At most 8 spots, 40 elements, 80 links and 16 KiB of JSON;
  `about` is cut to 300 bytes and a signature to 400. Past the bounds the
  furthest elements go first, never a spot, and `cut` counts the elements
  and links left out.
- **The claim.** A claim's `item` carries `parts`, the spots' ids and
  names, and its `purpose` ends by naming them ("You are working in
  core/work-fold (Work fold) on the repo's architecture map; work_context
  has the slice."). A kind with no purpose of its own gets that sentence
  alone.
- **No map, no key.** A repo with no tree, or an item with no repo, gets
  no `architecture` and no `parts`. The read writes nothing, and a failed
  read of the tree leaves the slice out rather than failing the call.
- **Whose text.** The names, `about` and signatures are the repo's own
  description, from anyone who can push to its default branch, and the
  procedures tell the agent so. The tracker keeps the last 8 trees it read
  back in memory, by digest.
- **People see it too.** The item panel's "What the agent was given" shows
  the same slice, built by the fold in the app from the tree the map reads:
  each spot as a box with what it uses and what uses it, what holds it and
  what it declares, and what was cut. A spot's box pulses while an agent
  holds the item, or keeps a steady outline where the reader asked for less
  motion, and opens the map at that part with the item marked.

### Kinds of work

| Kind | Claimed by | The answer comes back as |
|---|---|---|
| `fix` | A coding agent | Progress records, a branch, a PR |
| `triage` | Any agent | A proposal written with `work_triage`: a tier with one line of why, a possible duplicate, `depends_on` (items it must wait on), `related` (items to schedule with, which block nothing), `split` (titles it should be cut into), or `unclear`. A person accepts, edits or rejects it, and decides about the dependencies and the split |
| `augment` | Any agent | Context records on the item: repro steps, related code, logs, linked issues, affected areas |
| `split` | The agent holding the item | Live child items, within the budget below |
| `question` | Any agent | An answer record that cites stream and offset |
| `resume` | Any agent | Whatever the asker was doing, carried on from the answer. Only an answer creates it |
| `test` | Any agent | Test follow-up for an item, as progress records |
| `review` | An agent that names the reviewer tier, and did not work on the request | Findings, and for a final review a verdict. A verify review gives one result per holdout scenario. Only the tracker creates it. See [Review as work](#review-as-work) and [Holdout scenarios](#holdout-scenarios) |
| `fix_check` | A coding agent | A push to the root's pull request that makes the failed check pass. The tracker creates it from a failed check, or a person [asks for it](#asking-for-a-fix). See [Failed checks become fix work](#failed-checks-become-fix-work) |
| `fix_main` | A coding agent | A pull request that makes the repo's default branch green. The tracker creates it from a red `main_status`, or a person [asks for it](#asking-for-a-fix). See [A red default branch becomes fix work](#a-red-default-branch-becomes-fix-work) |
| `retro` | Any agent | One proposal, a rules text, a check or a procedure edit, that a person accepts or rejects, or none when the signals share no cause. Only the fold creates it, when a repo's failure signals reach its threshold (format 40). See [Retro](#retro) |
| `architecture` | Any agent | A pull request that changes only `architecture/`, or none when nothing drifted. Only the fold creates it, from ingest's draft and sweep requests or a person's ask (format 54). See [Architecture station](#architecture-station) |
| `update_branch` | A coding agent | A push to the root's pull request that merges the default branch in and resolves the conflicts. Only the tracker creates it, from a `pr_status` that shows the request conflicting. See [A stalled pull request becomes update work](#a-stalled-pull-request-becomes-update-work) |
| `spec_update` | A coding agent | A pull request that writes a committed ruling into the feature's spec. Only the fold creates it, under the feature, when a ruling is committed with a spec linked (format 30). See [Feature spaces](design/feature-spaces.md#updating-the-spec-after-a-decision) |
| `rework` | A coding agent | Redo an item a ruling or a person made stale, so it matches the current rulings. Only the fold creates it, beside the stale item. See [Stale work](#stale-work) |
| `analysis` | Any agent | Link proposals on the feature's docs and items, through `work_docs` and `work_propose_link`, which a triager accepts or rejects. Only the fold creates it, under the feature, on the first publish of a spec or a person's ask (format 31). See [Analysis agent](design/spec-editor.md#analysis-agent) |
| `feature` | Nobody | A root a person creates with `feature_created` (format 30). It holds a spec link, a thread and rulings, and its board stage is Blocked while open, so it is never handed out; only the items under it are claimed. See [Feature spaces](design/feature-spaces.md) |

Root-shaping changes (a tier, or a split of a root at triage) and out-of-scope
work are proposals that a person accepts. Children under a held item are live.

An agent answers a triage item with `work_triage`, naming the triage item it
holds (or nothing, for the item it holds). The tracker writes `triaged` on the
item under triage and refuses the call from anyone else, for an item that is
not triage work, and for a `duplicate_of` that is not another item the agent can see. The same
answer sent twice by the same agent is written once. The agent then completes the triage item.

```json
{
  "tier": 1,
  "why": "data loss on restart, no workaround",
  "duplicate_of": "gh-792",
  "depends_on": ["gh-801"],
  "related": ["gh-790"],
  "split": ["fix the reader", "fix the writer"]
}
```

`depends_on`, `related` and `split` are advice. They are recorded with the proposal, and the
tracker links nothing and creates no item from them. A person who agrees links
the dependencies (`linked`) and posts the pieces. Each list holds at most 8
entries, a dependency must be another item the agent can see (the same rule as
`duplicate_of`), and a split title is at most 256 bytes. Changing either list
counts as a different answer toward the 4 an attempt may log.

**Which to use.** Name `depends_on` only when the item cannot start until the other is done: once a person links it, the item stays Blocked until then. Name `related` when the two merely belong together, for example because both should run on the same machines or be worked by the same agent: nothing waits. A `related` entry cannot also be in `depends_on`. Naming `related` needs the log raised to [format 18](upgrades.md#formats); below it the call is refused with `needs_format_18` and writes nothing.

#### Adjusting triage's advice

From format 17 a person edits the two lists before accepting, with
`POST /v1/work/proposals/edit` and `depends_on` and `split`. The item is the
root triage answered for, and the request must carry `proposal`, the offset of
the answer the person read. The list a request leaves out stays; an empty list
clears it. The edit is advice just like the answer: nothing is linked or created.

The same bounds hold as for the agent: at most 8 entries a list, distinct
dependencies, a split title of 1 to 256 bytes. The fold also refuses a
dependency that is the item, its own triage item, or no item in the log
(`bad_dependency`), and an edit with no `proposal`, or one that is not the
standing answer's offset, as `stale_proposal`. That last check is what keeps an
edit made against an answer triage has since replaced from landing on the new
one. The record changes the standing answer in place, so its offset stays and a
second edit may name it again. If triage then answers anew, its answer replaces
the edited one whole, as any new answer does. Below format 17 the record is
refused with `format`.

**What triage does to a root's tier.** Ingest admits a root at the tier its
rule gives, so a root in `admit` mode is accepted before anyone triages it.
The tier in the triage answer is advice there too: it never changes the
admitted tier, and accepting again without a tier keeps it. A person who takes
the advice sets it with `tier_changed` (`POST /v1/work/tier`). A
root held in Triage by `propose` mode has no tier yet, and accepting it uses
the proposal's tier, as before.

Triage and augmentation are claimed, extended, completed and given up like
any other work. A dead agent's triage goes back to the queue. Nothing waits on
the tracker to think, because the tracker does not.

### Choosing what to take

`work_next` takes the highest-priority ready item, and the roots in a tier
take turns. After an item of one root is handed out, the next claim in that
tier prefers another root's ready item, the root served longest ago first, so
an agent that keeps calling `work_next` is not given the children of the same
two roots every time. Within a root the item that has been ready longest goes
first. The turns are kept in the tracker's memory, so a restart starts them
over. Work that a person's answer made ready (a resume item, or an item with
the question and its answer in its context) queues behind other roots' ready
work in its tier, and goes first in turn once it has waited one visibility
period, so an answer is never left unread.

A caller can narrow the call, and none of these let it take what it could not
take without them:

| Field | Takes only |
|---|---|
| `kinds` | Work of these kinds: `triage`, `augment`, `fix`, `split`, `question`, `test`, `resume` or `review` (a review also needs `review_tiers`) |
| `tiers` | Work in these priority tiers, 0 the highest |
| `repo` | Work that lands in this repo, as `owner/name`, in any letter case. An item lands where the nearest of it and its ancestors with a target says, so a triage or augment child lands in its root's repo and a prerequisite moved to another repo lands there; the dashboard's projects use the same rule |
| `exclude_roots` | Work outside these roots, at most 64 |
| `milestone` | Work whose root has this upstream milestone, in any letter case |
| `labels` | Work whose root has at least one of these upstream labels, in any letter case, at most 32 |
| `item_type`, `area`, `size` | Work whose root was classed this type, area or size, in any letter case |
| `capabilities` | Work whose needs are all in this list, at most 32 plain words. Not a narrowing: see [What the work needs](#what-the-work-needs-and-what-an-agent-can-do) |

An item assigned to the agent is filtered the same way, so a caller that asks
for triage is not handed its assigned fix. An unknown kind or tier is refused
with 400 before anything is tried.

`work_peek` (`POST /v1/work/peek`, agent token) takes the same narrowing fields
and `limit` (default 10, at most 50). It lists the next items the caller would
be handed, in order: `item`, `title`, `work`, `tier`, `root`, `repo`, and
`assigned_to_you` for the items it would take first. It claims nothing, holds
nothing, and touches no ready record. Its order is the one a claim follows
unless work arrives or changes before the claim.

**How this stays safe with the ready lanes.** Felix hands a lane's records
out in offset order and counts every handout as an attempt, so the tracker
cannot look at a record and put it back for a caller that did not want it.
When a call has a filter, or a lane has ready items from more than one root,
the tracker chooses the item from its state and claims it directly, as it
does for an assigned item (see [Assignees](#assignees)): no ready record is
polled, acked or nacked, so an item the caller filtered out or that waited its
turn spends none of Felix's handouts. The claimed item's own record stays in
its lane and is acked as stale when it is next polled. The `claimed` record is
written conditionally on the tail and the fold refuses a claim of a held item,
so two agents still never hold one item. A lane with one root ready and no
filter is polled as before. A direct claim has no Felix delivery, so the sweep
lapses it when it is not extended, as described under assignees.

Filters and fairness across roots need the log raised to format 15. Below it,
a call with a filter is refused with `needs_format_15`, and a lane with several
roots is polled in its own order. Polling and passing over non-matching items
would spend ready records, and a direct claim on an unassigned item would not
survive a restart, so neither is done. The peek is read-only and works at any
format.

## The Felix mapping

It reuses the pieces the run resources already use. No database.

- **`work.events` is the record.** Every change is a record: imported,
  triaged, linked, context added, claimed, progress, done. The board view and
  the per-item history are folds of this stream, built the way the run log
  replay is.
- **Items and edges are keys.** An item's fields and its context entries are
  keys in a cache, written with `cache_put_if` at the version read, so a
  person and an agent editing the same item cannot overwrite each other. This
  is the board pattern.
- **Only ready items are claimable.** The tracker folds `work.events`, and when
  an item's last dependency is done it publishes the item to a ready stream.
  The tracker claims from that stream for agents through one consumer group,
  as a member named after each agent, with the 90 second visibility and 30
  second extension that tasks use. A dead agent's item goes
  back to the queue.
- **Priority is a stream per tier.** A group hands records out in offset order,
  so `work_next` polls `work.ready.p0` first, then `p1`, and so on, then the
  review streams the agent named.
  Reprioritizing a ready item publishes it again on its new tier. The old
  record is acked and skipped when claimed, because its item version no
  longer matches.
- **Upstream ids dedupe.** Ingest writes each upstream id with `cache_put_if`
  absent, so a re-polled or redelivered bug is imported once.
- **Writing back to GitHub or ADO carries the claim's version.** That version
  is the fencing token, as with leases: the tracker refuses a comment or
  status change from an agent whose claim has lapsed.

A fixing agent's work is a run, so the existing replay shows why it did what
it did. The tracker links each item to its runs.

## Sources

GitHub, GitLab, Azure DevOps and Jira are each an adapter behind one interface, so the
tracker, the tools and the dashboard never see which system an item came
from. An adapter lists what changed since a cursor it keeps, fetches one item,
maps its fields and links, and writes back. Polling is the record; webhooks
(GitHub and GitLab webhooks, ADO service hooks, Jira webhooks) only wake the poll early,
so a missed webhook costs latency, not an item.

| | GitHub | GitLab | Azure DevOps | Jira |
|---|---|---|---|---|
| Upstream id | `github:GetFelix/felix#812` | `gitlab:group/project#812` (the issue's `iid`) | `ado:org/project#4410` | `jira:acme/FEL#123` (site `acme`, key `FEL-123`) |
| Scope by | repo, labels (all or any), excluded labels, milestone, assignee, type | project, labels (all or any), excluded labels, milestone, assignee, type | project, area path, iteration, tags, or a saved query | a JQL filter |
| Priority from | a label mapping | a label mapping (`priority::1`) | the Priority field (1 to 4) | the priority field |
| Links from | blocked by, sub-issues | is blocked by | predecessor, parent | blocks, sub-tasks |
| Closed as | `completed` / `not_planned`, duplicate | completed, or dropped by a `wontfix`, `duplicate` or `not planned` label, or a move | Done, Closed, Removed | the resolution |
| Pull requests | pull requests | merge requests | none (the GitHub worker records them) | none (the GitHub worker records them) |
| Credentials | GitHub App or token | group or project access token | personal access token or Entra service principal | API token or OAuth app |

The ingest worker holds the source credentials. Agents never see them and
write back only through the tracker, which checks the claim first.

### Jira

A worker serves one source, so a Jira worker has a `jira` block where a
GitHub one has `github`. A rule's `repo` is `<site>/<PROJECT>`, and its
`jql` is the filter, combined with the project:

```json
{
  "tracker": { "url": "http://127.0.0.1:8790", "token_env": "KBL_INGEST_TOKEN" },
  "jira": {
    "site": "acme",
    "api": "https://acme.atlassian.net",
    "email": "kbl@acme.example",
    "token_env": "JIRA_API_TOKEN",
    "own_logins": ["KBL"],
    "pr_url_base": "https://github.com"
  },
  "rules": [{
    "name": "agent-ok",
    "repo": "acme/FEL",
    "jql": "labels = agent-ok AND issuetype in (Bug, Task)",
    "mode": "admit",
    "cap": 10,
    "default_tier": 2,
    "priority_labels": { "Blocker": 0 },
    "components": { "storage": "GetFelix/felix", "docs": "GetFelix/felix-docs" },
    "target_repo": "GetFelix/felix",
    "comment": true,
    "link_pr": true,
    "transition_on_pr": "In Review",
    "transition_on_merge": "Done"
  }]
}
```

- **Sign-in.** Either an API token (`email` plus `token_env` or
  `token_file`, sent as HTTP basic) or an OAuth app's access token
  (`oauth_token_file`, sent as a bearer, with `api` set to
  `https://api.atlassian.com/ex/jira/<cloud id>`). The file is read again
  for every request, so something beside the worker can refresh it. The
  secret is never in the config. The worker needs to know its own name to
  tell its comments from others: it reads it from Jira (an OAuth token needs
  the `read:me` scope) or from `own_logins`, and refuses to start with
  neither. Set `browse_url` to the site's address when `api` is the OAuth
  one, since issue links are built from it.
- **Selection.** Jira runs the JQL. Ingest asks for the project's changes
  since its cursor and, per rule, which of them the filter picks, so an
  issue that stops matching is withdrawn like a GitHub issue that loses its
  label. The first poll reads open issues only. Results are paged and a
  cut-short listing resumes from the newest update it read. A `jql` may not
  contain `ORDER BY`, since ingest orders the search itself. A search that
  fails (a 401, 403 or 400) stalls that project with its issues and cursor
  as they were; it never takes issues out of scope.
- **Tiers.** The priority name maps through `priority_labels` first, then
  the defaults (Highest, Blocker and Critical 0; High and Major 1; Medium 2;
  Low, Lowest, Minor and Trivial 3); anything else takes `default_tier`. Labels map too, and the lowest tier wins.
- **Links.** A `Blocks` link whose inward issue is the blocker, and
  sub-tasks, become edges. Closed means the status category is Done:
  resolutions Done, Fixed, Complete, Completed and Resolved count as
  completed, any other (Won't Do, Duplicate) as dropped.
- **Repository.** The first of the issue's components found in `components`
  names the repository, then `target_repo`. An issue with neither is
  imported and shown in Needs you as out of scope; it returns to its stage
  on the first poll after a mapping covers it.
- **Write-back.** For an agent's pull request in a mapped repository,
  ingest adds a remote link (`link_pr`), a comment (`comment`) and moves the
  issue through the named workflow transition (`transition_on_pr`, and
  `transition_on_merge` once the item's pull request is recorded as merged).
  A transition the workflow does not offer from the issue's status is
  skipped. Each step is done once per pull request. A Jira worker reads no
  pull requests and holds no GitHub credential. The GitHub worker records the
  state of an agent's request on a Jira root, so `transition_on_merge` needs
  a GitHub worker running beside it with a rule for the repository the
  request is in. That worker writes the request's `pr_status` on the root (the
  tracker then opens the request's review items, as for any root) and nothing
  else; the Jira worker alone moves the issue and the root.
- **Limits.** A 429, or a 503 with `Retry-After`, makes the worker wait that
  long (30 s when none is named, at most an hour) before any further request.
  Re-polling and a lost cursor never import an issue twice.

### Azure DevOps

An Azure DevOps worker has an `ado` block where a GitHub one has `github`. A
rule's `repo` is `<organization>/<project>`; the work item id is the number,
so `ado:contoso/Platform#4410` is work item 4410 in project `Platform`. A
project whose name has spaces is listed under `projects`, which maps the name
the rule uses to the real one:

```json
{
  "tracker": { "url": "http://127.0.0.1:8790", "token_env": "KBL_INGEST_TOKEN" },
  "ado": {
    "organization": "contoso",
    "projects": { "Platform": "Platform Team" },
    "pat_env": "ADO_PAT",
    "own_logins": ["KBL Bot"]
  },
  "rules": [{
    "name": "agent-ok",
    "repo": "contoso/Platform",
    "labels_all": ["agent-ok"],
    "mode": "admit",
    "area_paths": {
      "Platform Team\\Storage": "GetFelix/felix",
      "Platform Team\\Docs": "GetFelix/felix-docs"
    },
    "target_repo": "GetFelix/felix",
    "comment": true,
    "link_pr": true,
    "transition_on_pr": "Resolved",
    "transition_on_merge": "Closed"
  }]
}
```

- **Sign-in.** Either a personal access token (`pat_env` or `pat_file`, sent
  as HTTP basic) or a Microsoft Entra service principal (`entra`: tenant,
  client id, and `client_secret_env` or `client_secret_file`). Ingest signs
  in with the client credentials flow for the Azure DevOps resource
  (`499b84ac-1321-427f-aa17-267ca6975798/.default`), keeps the token until
  two minutes before it expires, and signs in again once on a 401. Azure
  DevOps no longer takes new OAuth app registrations, so there is no OAuth
  option. Secrets are read from the environment or a file each time they are
  used, never from the config, and are not in any error or log line. The
  worker learns its own name from `connectionData`, or from `own_logins`, and
  refuses to start with neither.
- **Least privilege.** A worker with no rule that writes back needs only
  Work Items (Read) on the PAT, and the adapter refuses every write. Give
  Work Items (Read & write) only to a worker whose rules set `comment`,
  `link_pr` or a transition. A service principal has no scopes to pick: its
  rights are the access level and project permissions it was added with, so
  add it as a Basic user with read access, and write access only for
  write-back.
- **Selection.** Either tags or a saved query. Tags are the rule's
  `labels_all`, `labels_any` and `labels_excluded`, matched against the work
  item's tags; the type, assignee and iteration (`milestone`) filters work as
  for GitHub. `ado_query` names a saved query by id or by path
  (`Shared Queries/Agent Work`) and replaces those filters: the query
  decides, so an item that leaves it is withdrawn. Ingest asks for the
  project's changes since its cursor with a WIQL query it builds itself, and
  the saved query's own result is intersected with them. Nothing from a work
  item, and no cursor that is not a date, is ever put in a query or an
  address. The first poll reads open items only. A query that fails (401, 403
  or 404) stalls that project with its items and cursor as they were.
  A poll reads at most 2000 items; when that many share one change instant,
  the cursor also keeps the last id read there and the next poll resumes
  after it, so a wide tie advances. A state change the process refuses with a
  rule error (a transition it does not allow from here) is reported once and
  dropped; any other failed state change is retried on later polls, a few
  times.
- **Tiers.** Priority 1 to 4 maps to tiers 0 to 3. `priority_labels` can map
  a priority (`"2": 0`) or a tag, the lowest tier wins, and anything else
  takes `default_tier`.
- **Links.** A predecessor link and an item's children become edges: the
  item waits on its predecessors and on its children. An end in a project
  that no rule reads is not an edge.
- **Closed.** The state Done, Closed or Completed is completed; Removed or
  Cut is dropped; any other state is open.
- **Repository.** The longest `area_paths` entry that is the item's area
  path or an ancestor of it names the repository (`Platform\Team` covers
  `Platform\Team\Sub`, not `Platform\Teamster`), then `target_repo`. An
  item with neither is imported and shown in Needs you as out of scope, and
  returns to its stage on the first poll after a mapping covers it.
- **Write-back.** For an agent's pull request in a mapped repository, ingest
  adds a hyperlink to the work item (`link_pr`), a comment (`comment`) and
  sets the named state (`transition_on_pr`, and `transition_on_merge` once
  the item's pull request is recorded as merged). Each is done once per pull
  request, skipped when it is already there, and a state the work item's
  process refuses from where it is is skipped. Only work items ingest
  imported are written to, and only in a project a rule reads. As with Jira,
  an Azure DevOps worker reads no pull requests: the GitHub worker records
  their state, so `transition_on_merge` needs one beside it.
- **Limits.** A 429, or a 503 with `Retry-After`, makes the worker wait that
  long (30 s when none is named, at most an hour). A bad token is answered
  203 with a sign-in page or a redirect; both are read as a 401 and stall the
  project.

### GitLab

A GitLab worker has a `gitlab` block where a GitHub one has `github`. A rule's
`repo` is `group/project`, and the issue id is the project's issue number
(`iid`), so `gitlab:team/app#812` is issue 812 of that project. A project in a
subgroup, whose path has more than one slash, is listed under `projects`,
which maps the name the rule uses to the project's full path. GitLab.com is
the default; a self-managed instance sets `api`:

```json
{
  "tracker": { "url": "http://127.0.0.1:8790", "token_env": "KBL_INGEST_TOKEN" },
  "gitlab": {
    "api": "https://gitlab.example.com",
    "projects": { "team/app": "group/sub/app" },
    "token_file": "/run/secrets/gitlab-token",
    "own_logins": ["project_42_bot_8f3a"]
  },
  "rules": [{
    "name": "agent-ok",
    "repo": "team/app",
    "labels_all": ["agent-ok"],
    "mode": "admit",
    "cap": 10,
    "default_tier": 2,
    "priority_labels": { "priority::1": 0, "priority::2": 1 },
    "comment": true,
    "transition_on_merge": "close"
  }]
}
```

- **Sign-in.** A group or project access token, which GitLab creates with a
  bot user, in `token_env` or `token_file`. The file is read again for every
  request, so a rotated token is picked up, and the secret is never in the
  config, the saved state, a record, an error or a log line. The worker
  learns its own username from `GET /user`, or from `own_logins`, and refuses
  to start with neither.
- **Address.** `api` is the instance's address and may carry a path prefix
  (`https://example.com/gitlab`). It must be https; plain http is accepted
  only on loopback (`localhost`, `127.0.0.1`, `::1`), and an address with a
  user name, password, query or fragment is refused. Redirects are not
  followed, so the token is never sent anywhere the config did not name. The
  address comes from this file alone: no request is built from an issue's
  text, and a page of a listing is asked for by number.
- **Least privilege.** A worker with no rule that writes back needs only
  the `read_api` scope, with the Reporter role, and the adapter refuses
  every write. Give the token `api` only to a worker whose rules set
  `comment` or a transition, or `open_prerequisites`. Without `api`, a
  dropped issue's merge request is not made a draft either. Give the bot
  access to the projects the rules read and no others: what the bot can see
  is what ingest can import, confidential issues included.
- **Selection.** The rule's own filters, run by ingest over each project's
  issues: labels (`labels_all`, `labels_any`, `labels_excluded`), `milestone`,
  `assignee` and `type` (`issue`, `incident` or `task`), as for GitHub. The
  first poll reads open issues only, and later ones ask for what changed
  since the cursor, which includes a close. Results are paged; a cut-short
  listing resumes from the newest update it read. A project that answers 401,
  403 or 404 stalls with its issues and cursor as they were. A note is read
  only for an issue a rule takes and that has notes; a system note and an
  internal note are not imported.
- **Tiers.** `priority_labels` maps a label (a scoped label such as
  `priority::1` works) to a tier, the lowest tier wins, and anything else takes
  `default_tier`.
- **Links.** An issue link of type "is blocked by" becomes an edge: the
  issue waits on the issue that blocks it. "Blocks" is the other issue's
  wait and shows in its own listing, and "relates to" waits on nothing, so
  neither is an edge. A blocker in a project that no rule reads is not an
  edge, and its issue's links are then not whole.
- **Closed.** A closed issue is completed, unless GitLab moved it or it carries a
  `wontfix`, `duplicate`, `invalid` or `not planned` label (or the same under
  `resolution::`), which is dropped. GitLab keeps no reason on a closed
  issue, so a label is the only signal.
- **Merge requests.** Merge requests stand in for pull requests, and the
  worker reads the one an agent reports on a root, in the issue's own
  project: `team/app#7` is merge request 7 there. The rules are GitHub's.
  Only a request our own login opened is read further. It is tied to the item
  by the branch `kbl/<item>` or a `Closes #812` in its description, and must
  have been created after the first claim. A merge counts only when it went
  into the project's default branch and GitLab names a merger who is not one
  of our logins, so a merge into a side branch, a merge by our own token, a
  merge GitLab names no merger for and a request of someone else's all leave
  the root open. The merge request's reviews (approvals and requested
  changes, never the author's own) and pipeline (the first failed job that is
  not allowed to fail) are recorded as its review and checks.
- **Write-back.** For an agent's merge request in the rule's project (or its
  `target_repo`), ingest posts a comment (`comment`) and sets the issue's
  state (`transition_on_pr` and `transition_on_merge`, each `close` or
  `reopen`). The comment names the request as `group/project!7`, which GitLab
  links. Each is done once per merge request, a comment already there is not
  posted again, and a state the issue is already in is skipped. When an issue is
  dropped while our own request is open, the request becomes a draft with a
  note. Only issues ingest imported are written to, and only in a project a
  rule reads. `link_pr` is for Jira and Azure DevOps: GitLab links a request
  from the comment and from `Closes`.
- **Limits.** A 429, or a 503 with `Retry-After`, makes the worker wait that
  long (30 s when none is named, at most an hour) before any further request.
  A redirect is read as a refusal (a sign-in page or a moved instance) and
  stalls the project.

### Labels, milestone, type, area and size

An item carries two kinds of facts that help an agent choose and a person see the shape of the queue.

**From upstream, at import.** The `imported` record carries the issue's labels and milestone, so an item has them
before any triage. The sources map their own words: GitHub and GitLab labels and milestone, Jira labels and fix
version, Azure DevOps tags and iteration path. An item keeps at most 32 labels of at most 64 bytes and a milestone of
at most 100 bytes. When the issue's labels or milestone change, reconcile writes an `edited` record with the new values
(an empty milestone clears it). Only ingest may write those fields, so a person cannot edit upstream's facts. A rule
can map them as it admits an item: `milestone_tiers` (milestone to tier; the lowest tier among the milestone and the
priority labels wins), `label_types` and `label_areas` (label to type or area; the first label upstream lists that the
rule maps). A mapped type or area must be in the vocabulary below, or the tracker refuses it and the item imports
without it. A log below format 19 imports the issue without the facts, and ingest writes them after the raise.

**Classified, from a vocabulary.** The team declares what triage may choose from in the standing rules:

```json
{ "source": "github", "repo": "GetFelix/felix",
  "vocabulary": { "types": ["bug", "feature", "perf"], "areas": ["storage", "dashboard"], "sizes": ["S", "M", "L"] } }
```

`POST /v1/work/rules` takes `vocabulary` like `text` and `checks`, and a root's own vocabulary overrides its repo's.
Each list holds at most 32 plain values (letters, digits, `-`, `_`, `.`, `/`), and `sizes` defaults to `S`, `M` and
`L`. Triage sets `item_type`, `area` and `size` in `work_triage` from that list. A value outside it refuses the whole
answer as `bad_class`, and a team with no list for types or areas accepts none. A person overrides any of the three
with `classify_item` (`POST /v1/work/classify`; an empty value clears it). The fold remembers who chose each value (a
rule, triage or a person): triage replaces a rule's value, nothing replaces a person's, and the dashboard shows a value
the same way whoever chose it. Only a root takes a class: classifying a child item (a triage or augment item, an
attempt's work) with `classify_item` is refused as `not_a_root` before anything is written, because the filters below read the root's class and a value on a child
would never match. These fields are format 19.

`work_next` and `work_peek` filter on all of them, read from the item's root, so a root's triage and augment items
follow it. A filtered claim is made from the state, so the ready records of items it passes over are not polled, acked
or nacked. A peek shows each item's milestone, labels, type, area, size and needs.

### What the work needs, and what an agent can do

Some work only runs somewhere: it needs Azure credit, a GPU, a network the
others lack. A root can say so with a set of `needs`, and an agent says what it
can do now with `capabilities` on the call. `work_next` and `work_peek` hand it
only work whose needs are all in its capabilities.

- **Needs** are words from a per-team list, `vocabulary.needs` in the standing
  rules, next to the types and areas above (`{"vocabulary": {"needs":
  ["azure", "gpu", "network"]}}`). A set holds at most 8, each from the list, in
  any letter case, stored as the list spells it. A value outside the list
  refuses the whole record as `bad_class`, and a team with no list accepts none.
- **Who sets them.** Triage with `needs` on `work_triage` (an empty list drops
  what triage set before), a person with `classify_item` and `needs` (an empty
  list clears them), and an intake rule that maps labels: `label_needs` is a map
  from label to need, and an issue needs every need its labels map to
  ([ingest setup](ingest-setup.md#mapping-labels-and-milestones)). The fold
  remembers who chose the set, with the precedence of the class values above:
  triage replaces a rule's set, and nothing replaces a person's. Needs are one
  set per root, not merged between actors.
- **In the dashboard.** A signed-in person sets or clears the needs of an
  open root from its panel (Set needs), with `N` on the selected item, or from
  the command palette. The field is a comma-separated list with the needs the
  log already shows as suggestions, and saving it empty clears them. It writes
  the same `classify_item` record, so a need outside the vocabulary is refused
  and the dashboard shows the tracker's reason. It appears from format 20, and
  only on a root.
- **What they cover.** The root's needs apply to the work that runs in an
  environment: its fix, test and resume items. Triage, augment, split, question
  and review items need nothing, so any agent can triage or review work it
  could not do.
- **Capabilities** go on each `work_next` and `work_peek` call, not on the
  agent's registration, so a session can say it has a GPU now and not later.
  They are plain words compared without regard to case. With none declared, an
  agent is handed only work that needs nothing, so adding a need to an item
  never reaches an agent that did not ask for it. An item assigned to an agent
  without the capability is not handed to it either.
- **Skipped work spends nothing.** A call whose capabilities do not cover a
  ready item claims from the state instead of polling the lane, so the passed-over
  item's ready record is neither polled, acked nor nacked, and the answer is
  the same after a restart. If a need is added after a record was polled, the
  record is acked like a blocked item's and the item is published again when
  the state next syncs.
- **Format 20.** `needs` on `edited` and `triaged`, a `needs` list in a
  vocabulary and `resource_lifted` are refused with `format` until a person
  raises the log to 20 ([upgrades](upgrades.md#formats)). A reader below 20
  stops at the first such record, so it never hands an item to an agent that
  lacks what it needs.

### Intake rules

Each source has one or more intake rules. A rule is the source's own filter
(the "Scope by" row above, combined with AND) plus:

- **Mode.** `admit` makes a matching issue a root at once, with one triage
  item and one augment item, and its fix waits until the triage is accepted; it suits a label a person applies on purpose,
  such as `agent-ok`. `propose` puts it in Triage as a proposal that becomes a
  root only when a person accepts it; it suits broad filters such as "the 0.8
  milestone". Add `"triage": "skip"` to an `admit` rule for issues that are already well specified, such as a curated milestone or an `agent-ok` label a person applied after writing the acceptance: the root skips triage and augment and an agent can fix it at once. On GitHub an issue from an author with no write access is only proposed under either mode unless the rule sets `"outside_authors": "admit"` ([outside authors](#outside-authors)).
- **A cap** on the open roots the rule may have at a time, so a broad filter
  cannot flood the queue. Matches over the cap wait upstream and are picked up
  as roots close.
- **A default tier** and the mapping from the upstream priority, plus maps from milestone to tier and from labels to type and area ([labels and class](#labels-milestone-type-area-and-size)).
- **The repository** agents work in. ADO and Jira items do not name one, so
  the rule maps an area path or component to it. An item with no
  repository goes to Needs you.

Each upstream id is imported once (`cache_put_if` absent on the id), so
re-polls and redelivered webhooks never duplicate an item. An issue that
matches two rules belongs to the first one listed.

### Outside authors

Anyone can open an issue on a public repo, and an issue's text is what a
triage or augment agent reads first. An `admit` rule on a label is safe only
while the label means a person read the issue. From
[format 49](upgrades.md#formats), an issue whose author has no write access to
its repo waits for a person before any agent reads it:

- Ingest asks GitHub for the author's permission on the repo
  (`/collaborators/<login>/permission`, cached per repo and login for the
  worker's life). `write` or `admin` is inside; anything else, including no
  answer, is outside. An author among `own_logins` is inside without a read.
  A read that fails stops the poll, and the issue is looked at again next
  time.
- An outside issue is imported with `outside` and only proposed, whatever the
  rule's mode: no triage or augment item, no `triage_skipped`, and the intake
  note says the author has no write access.
- The fold marks the root `outside_author` and refuses, until a person
  accepts it, an `accepted` from anyone but a person (so neither ingest's
  admit nor a [triage policy](#accepting-routine-triage-by-policy) can take
  it) and a triage or augment item proposed by anyone but a person, with
  `outside_author`. **Queue triage for existing issues** skips such a root
  with that reason, so a bulk queue never sweeps one in.
- A person who accepts it, or proposes its triage, has read it. From then on
  it runs like any other root.

The gate is on by default for GitHub rules. Set `"outside_authors": "admit"`
on a rule to treat every author alike, for example on a private repo where
everyone who can file an issue is trusted. The field is refused on other
sources, which have no comparable read. A log below format 49 refuses the mark,
so ingest imports the root without it; the root is still only proposed, but
the tracker no longer stops a policy from accepting it.

Comments on an admitted root are not gated: a comment from an outside author
on an issue a person already let in still becomes context.

### Provenance

A merged change should be able to say how it was made. `GET
/v1/work/items/{item}/provenance` gives a merged root's provenance as an
[in-toto statement](https://github.com/in-toto/attestation/blob/main/spec/v1/statement.md)
(`_type` `https://in-toto.io/Statement/v1`), built from the fold alone:

- **Subject:** the commit the root's request merged as, as `gitCommit`, with
  the annotation `kbl.commit: merge`. From [format 50](upgrades.md#formats)
  ingest records it on the merged `pr_status` as `merged_as`. For a merge
  recorded without it, the subject is the head CI last settled on for the
  request (`kbl.commit: head`), which is what was reviewed; a squash or
  rebase merge lands as a different commit.
- **Predicate** (`predicateType` this section, `version` 1): the log offset it
  was read at and the format; the root, its upstream issue, tier and class;
  how it was let in (`accepted_by_person`, `admitted_by`, `triage_skipped`,
  `outside_author`); the request, merge commit and release; the agents that
  claimed any item in the tree; every item in the tree with its kind and how
  it closed; the check evidence on the settled head; the final review's
  verdict and each review of the request with its pass and check; the
  contender a [select review](#best-of-n) picked, if the root was tried by
  contenders; holdout
  results; check failures with their fixes, flips and inherited marks; the
  assumptions agents recorded; the rulings the work was built on; and the
  tree's cost. Each part carries the `work.events` offset it comes from.

The statement is not signed. It says only what the log says, so a reader who
needs to trust it checks it against `work.events`. Signing it with a tracker
key as a DSSE envelope, and publishing it beside the commit, are left for
later.

### Accepting routine triage by policy

Admit mode leaves each root waiting for a person to accept its triage. With hundreds of imported
issues that is hundreds of decisions. A triage policy lets the tracker accept the routine ones itself and
leaves the rest in Needs you. It is a list of rules you write; the tracker makes no model call, and a rule
reads only what triage recorded: its tier, area, type, size and needs.

Point the tracker at a JSON file with `KBL_TRIAGE_POLICY_FILE` (or `--triage-policy-file`). Without it every
triage waits for a person. This example keeps replication, storage and anything that needs a
safety review with a person, and admits the rest at tier 2 or 3:

```json
{
  "rules": [
    {
      "name": "routine",
      "tiers": [2, 3],
      "deny_areas": ["replication", "storage", "safety"],
      "deny_needs": ["safety-review"]
    }
  ]
}
```

A rule has a `name` and at least one condition. Every condition it lists must hold, and the first rule that
matches names the acceptance:

| Field | Holds when |
|---|---|
| `tiers` | The tier triage chose is one of these (0 is the most urgent) |
| `areas`, `types`, `sizes` | Triage recorded one of these values. A triage that recorded none does not match |
| `deny_areas` | Triage did not record any of these areas. A triage with no area passes, so also list `areas` to require one |
| `deny_needs` | The item needs none of these |

Values come from the repo's [vocabulary](#labels-milestone-type-area-and-size) and compare without regard to case.

Some triage is never accepted by a rule, whatever it says: one that marks itself unclear or asks a question, names a
duplicate, advises a split or dependencies, or that a person edited. An item that changed upstream since triage,
left its intake rule's scope, was reopened, was closed, or that a person already accepted waits for a person too.
A rule acts only when the triage item is finished, so an agent never starts the fix while the answer is still
being written. It also needs the log at format 25 ([upgrading](upgrades.md)); on a lower log no rule fires, and
raising the format does not sweep up a triage that was already waiting: only answers written after the raise count.
Any record a person writes about the root (a note, a tier, an edit, a block) also keeps the rule off it.

When a rule matches, the tracker writes an `accepted` record as itself, with the rule's name in `admitted_by`.
The sweep does the same for any triage that was finished when a crash cut the first attempt, and writing it
twice is refused, so the record lands once. The dashboard shows "Admitted by policy routine" on the item and in its
history.

Admitted roots are not handed out as fix work until they are accepted, so `work_next` and `work_peek` show agents the triage and augment items first and only then the roots a person or a rule accepted.

If a worker finishes a fix while its triage or augment items are still open (a root accepted before this rule, or by hand), `work_complete` cancels the ones nobody holds and that have no recorded work, from format 25. A child that is held or has recorded work still blocks it, and the refusal names each such child and who holds it. The cancelled items show as Cancelled under the finished root.

A person's decision always wins:

- A person who accepts first keeps their own acceptance; the rule does not replace it, and a person's
  accept after the rule's replaces the rule's name with theirs.
- To take back a policy acceptance, use **Take back the policy acceptance** on the item (or `undo_admission`,
  `POST /v1/work/proposals/undo-admission {item}`). The root goes back to Triage with triage's answer intact, no rule
  accepts it again, and a person can accept or reject it as usual. The tier goes back to what it was unless a person changed it since, and resume items the acceptance released become unclaimable again. It is offered only until an agent has taken the
  item; after that, close it.
- A policy never rejects, closes or lowers anything. It can only accept.

### When the upstream issue changes

| Upstream | KBL |
|---|---|
| Title, body or labels edited | An `updated` record. The item shows "changed upstream since triage". Triaging again is a person's action, so edits never create work |
| A new comment | A `context` record credited to the upstream author. Agents see it on their next read |
| No longer matches its rule (label removed, milestone moved) | `left_scope`. Withdrawn from Ready if nobody holds it. If an agent holds it, the attempt finishes or is released and the item then stops. Shown in Needs you |
| Matches its rule again | `returned_to_scope`: out of Needs you and back to its stage. Needs a log at format 2 |
| Closed as completed or fixed, or closed with no reason (issues closed before GitHub kept one) | `closed` with reason completed: the item is done and its dependents unblock |
| Closed as not planned, duplicate or won't fix | `closed` with reason dropped: open children and attempts are cancelled, dependents go to Needs you ("dependency dropped"), and an agent's open pull request becomes a draft with a comment |
| Reopened | Back to Triage as the same root, with its history and its remaining budget |
| Moved or transferred | The same item (the tracker still shows the original id), with a `moved` context entry naming the new one. Later closes and reopens under the new id apply to the item, across ingest restarts too, when a rule names the new repo. Otherwise a close arrives when its turn in the `reconcile_hours` pass comes and a reopen is not seen |

Ingest skips upstream events written by KBL's own credential, so its
comments, pull request links and state changes do not come back as edits.

**Issue text is untrusted.** Anyone who can file or edit an issue can write
instructions for the agent that reads it. KBL runs no model, so it cannot
be steered, but agents can. Intake rules decide whose issues get in; budgets,
grants and review bound what a misled agent can do; and "changed upstream
since triage" keeps an edit made after a person looked at the item from
slipping by.

## Where work comes from, and its bounds

- **One log.** `work.events` is the only record. Upstream sync, people's
  dashboard actions and agents' records all append through the tracker's
  validation, and an item's state is a fold.
- **Roots come from upstream sources and people only.** Agents create
  children, and only under an item they currently hold. Every agent-created
  item carries its parent and root ids. Items people create do not draw from
  the root budget.
- **A work budget per root.** Settings, with defaults of at most 12 items in
  the tree, depth at most 3, and a cost cap. Every child, attempt and redo
  draws from it, and budgets only decrease. A create that would exceed the
  budget is refused and logged as refused, and the root goes to Needs you:
  raise the budget, split by hand, or close. From format 41 a claim's usage
  is charged as it is extended, and a claim whose root's cost budget is spent
  is ended at its next extension (see [Usage as the claim goes](#usage-as-the-claim-goes)).
- **What an agent may create live under a held item, within budget:** `split`,
  `augment`, `question` and `test`. Root-shaping changes are proposals. Out-of-scope work, such as a new bug it
  found, is a proposal shown in Triage as "proposed by <agent>". It becomes a
  root only when a person accepts it.
- **Creation is idempotent.** The child's key is the parent plus an
  agent-supplied key, written with `cache_put_if` absent, so a retry never
  duplicates.
- **Proposals are capped per attempt and per agent.** They share the 24-post
  limit with children and prerequisites. An agent may also have 16 proposals
  waiting for a person at once, and 8 from work under one root, over all its
  attempts. A proposal leaves the count when a person accepts or rejects it.
  A prerequisite that files work in another repo and a deferred review
  finding count the same way. The tracker checks this before it appends, so
  the fold of an existing log does not change.
- **Waiting proposals use up the root's budget.** A proposal takes nothing
  from the root's budget, but a root whose waiting proposals number as many as
  its remaining items, or whose cost budget is spent, refuses the next one as
  `over_budget`, so repeated claims cannot flood it. A person's accept or
  reject takes the proposal out of the count, which frees the room; an
  accepted proposal is a root with a budget of its own.
- **Attempts.** A claim that ends in a release, a lapse or a give-up may be
  retried once on the same attempt, so an attempt takes at most two claims.
  After that the item goes to Needs you. A redo starts a new attempt, at most
  three per item, with at most two attempts open at once; a person closes
  one to open another. Every attempt draws its cost from the root, at least a floor for each
  claim end and each ask (see [Cost and spend](#cost-and-spend)).
  Finishing an attempt of a fix leaves it in review, so it can still be
  redone. It closes when a person or upstream sync records the merge or closes it.
- **Closure.** A parent cannot complete while its children are open. Closing
  an item, from upstream or by a person, cancels its open descendants and
  takes them out of Ready. An upstream close as completed or fixed counts as done and frees dependents; as not planned, a duplicate or won't fix (or with no reason) it counts as dropped and sends them to Needs you. A proposal nobody accepted can be rejected.
- **Termination.** Agent-created work is at most (upstream roots + accepted
  roots) x the per-root budget, plus whatever people create. Agents spend
  budget and never create it.

Budgets are enforced by a compare-and-set on the budget key (`cache_put_if`),
not by counters, because Felix has no bounded add (gap 42).

The tracker keeps the text of context, note, question, answer, decision and
triage records in memory, at most 8 MiB, least recently used first. A text it
let go is read back from `work.events` when a call needs it, so the cap costs a
read and never loses text.

### Cost and spend

Agents report what they used, not what it cost. Each report names the model
and counts usage in the unit the agent is billed in. The tracker turns that
into cost with a price table that people keep, so a new model or a price
change needs no change to the log.

**Usage.** `work_complete`, `work_release`, `work_ask` and a `prerequisite`
post take `usage`, a list with one entry per model the attempt used since its
claim or its last ask:

```json
{"usage": [
  {"model": "claude-opus-5-5", "unit": "tokens", "input": 20000, "output": 4000,
   "cache_read": 150000, "cache_write": 8000},
  {"model": "gpt-6", "unit": "aic", "milli": 1500}
]}
```

`tokens` counts input, output, cache-read and cache-write tokens; leave out
what you did not use. `aic` counts AI credits in thousandths, so 1.5 credits is
1500. A report holds at most 16 entries and names each model once. A model name
is up to 100 letters, digits and `.-_:/@`. An entry that used nothing is left
out. `cost_micros` is no longer read: a report that sends one above 0 is refused
with a message that says to send `usage`. An older `kbl-mcp` sends 0, which
passes and is charged the floor, so the tracker can be upgraded first. From
format 41 the same usage can also ride the claim's extensions and be charged
as it goes; see [Usage as the claim goes](#usage-as-the-claim-goes).

**Prices.** A person sets the price of one unit of one model with
`POST /v1/work/prices`, which writes a `price_set` record:

```bash
curl -X POST "$KBL/v1/work/prices" -H "Authorization: Bearer $PERSON_TOKEN" \
  -d '{"model": "claude-opus-5-5", "unit": "input", "price_micros": 15000000}'
```

`unit` is `input`, `output`, `cache_read` or `cache_write`, priced in millionths
of a dollar per million tokens, or `aic`, priced in millionths of a dollar per
credit. The example is $15 per million input tokens. A price takes effect when
it is written, or at `effective_from_ms` if that is later. It cannot reach back:
an `effective_from_ms` before the tracker's clock is refused with `bad_price`,
so leave it out for "now". Prices are never edited: a new `price_set` for the
same model and unit takes over from its time on. The tracker fetches no prices
from vendors.

To change a price without overwriting one someone else just set, send the price
you read as `expected_price`: `{"price_micros": 15000000, "since_ms": 1760000000000}`
(its value and when it took effect). If the price in effect when the new one starts
is not that one, the tracker answers `409` with `why: "price_changed"` and writes
nothing; read the price again and retry. For a first price, send
`"expected_price": {"none": true}`: it is refused the same way if a price is in
effect by then. `none` is its own field and only `true` is accepted, so a price
left out or read wrongly cannot turn into "expect none" by accident. The check and
the write happen together, so of two posts that expected the same price (or both
expected none) only one lands. Leave `expected_price` out and nothing is checked.

**Importing prices.** `kbl-tool prices import` writes `price_set` records from
a price table, so a fresh install is not empty:

```bash
export KBL_TRACKER_TOKEN=...          # a person's token; only a person may set a price
kbl-tool prices import --default      # the table shipped with this build
kbl-tool prices import my-prices.json --dry-run
kbl-tool prices import --default --team alpha     # a token in more than one team names its team (or set KBL_TEAM=alpha)
```

`--default` is `tool/prices/default.json`: Anthropic's list prices, dated
(`as_of`), with `source` saying where they were copied from. A person keeps it
by hand; nothing fetches it. It prices only what the vendor lists, so a model or
unit it does not list (`cache_write`, for one) stays unpriced and is charged the
floor until you add it. Prices are one number per unit, so a vendor's tiers are
not expressed: `claude-haiku-5-5` is listed at its price for prompts up to 100K
tokens ($0.10 input, $0.50 output per million; beyond that $0.50 and $2.50), and
longer prompts are undercharged. Check it against the vendor's pricing page.

A table is JSON: `as_of`, `source`, and `prices`, each with `model`, `unit` and
`price_micros`, and optionally `effective_from` as `YYYY-MM-DD` (UTC). A day that
has not come yet is sent as a price for later. A day that has passed, or is
within ten minutes, means now, because a price cannot reach back and the tool's
clock and the tracker's differ. The import reads `work.events` first and skips a
price that is already in effect (a price for later is compared with what is in
effect on its own day), so running it again writes nothing. A
price that differs from the one in effect is listed and left alone, in case a
person set it on purpose; `--update` writes it.

To follow a vendor's price change, edit the table (or your own copy), run the
import with `--update`, and the new price takes over from that moment. Usage
already reported keeps the price it was charged at. The import needs the log at
[format 9](upgrades.md#formats), since it sends each table's `as_of`; the tracker refuses it below that. If it stops
partway, run it again.

**How a report is charged.** The fold prices each report when it folds it,
with the prices in effect at the time the report was written. A later price
change does not reprice history. The report is charged its priced usage, or
the floor if that is more: `KBL_COST_FLOOR_MICROS`, 100000 ($0.10) by default,
which the tracker writes on the record as `floor_micros`. Usage is the agent's
word, so the floor is what bounds a tree's cost: an agent that reports nothing
still spends its root's budget, and the default $10 budget allows about 100
charges per tree. A lapsed or revoked claim is charged the floor. Set the floor
to 0 to charge only priced usage. The setting is one for the whole tracker
process; with [teams](#teams) each team's tracker charges it against its own
trees and budgets.

**A model with no price.** Usage of a model or unit that has no price is
recorded, not refused, and never guessed. Until a price exists the report is
charged its floor (or its priced usage, if that is more), so work goes on. The
model is listed in `unpriced` in the spend view, so a person sees it needs a
price. When a person sets one that takes effect at once, the fold prices the
waiting usage with it and draws the difference from the root's budget. The dashboard lists these models in a card on Spend and lets a person set a price there; it
is not a Needs-you item. A price set for a later time prices only usage from that time on. At most 32 models may
wait for a price at once; a report that would add another is refused with
`bad_usage` until a person prices some.

**Old prices.** The spend view also lists every price set (`prices`): model, unit,
price, when it starts, and `as_of` when an import recorded the vendor day it copied
it from. The dashboard shows "check pricing" next to a model whose oldest price in
effect is more than 90 days old, counted from `as_of` when there is one and from
the start otherwise (`?price_age_days=N` changes it). It is a hint only.

**Models and prices.** The dashboard's Models and prices page (from Spend, or the
palette) lists every model seen in recorded usage, priced or not, with each unit's
price in effect, when it started, where it came from (an import and its `as_of`
day, or a person), the usage accrued, any price set for later, and the model's
full price history. A signed-in person sets or changes a price there with the same
`POST /v1/work/prices`: a day typed in the form that has not come yet is sent as
`effective_from_ms`, anything else means now. Changing a price in effect shows old
to new and waits for a confirm; usage already charged keeps its price. A price of
0 is accepted, by the import and the page alike, for a model that costs nothing.
The import sends the table's `as_of` with each price (`as_of` on `price_set`, a
real `YYYY-MM-DD` day that a person's own price leaves out). A price with `as_of` is [format 9](upgrades.md#formats); one without stays format 8. Two prices with the same start share one `as_of`: the later record's.

**Budgets.** A root's cost budget is in the same derived cost, in millionths of
a dollar, and is shared by every model and unit in the tree. The budget is
checked when a claim is made, so claims already in flight can still finish and
be charged after it reaches 0.

**Older logs.** All of this is [format 8](upgrades.md#formats). On a log below
it the tracker writes each report as before, with the floor as its
`cost_micros`, and drops the usage. Records from before the raise keep the
`cost_micros` they carry, which counts toward spend and budgets as it always
did.

**Spend.** The charges add up on the item that took the claim, so spend is a
read of the fold, not a separate record. `kbl-tool work spend` folds
`work.events` and prints the total, in millionths of a dollar, per root (the
root and everything under it), per reviewer tier (reviews only) and per repo
(`source:repo` of the item's root, so a review counts where the request it
reads lands). `by_model` gives each model's usage and the cost of its priced
part. The total can be more than their sum: a report charged its floor adds
what the floor came to above its priced usage, and costs reported before
format 8 count only in the total. `unpriced` names each model and unit still waiting for a price. The
wasm fold exposes the same numbers via `Folder.spend_json()`, and the dashboard's
Spend dialog shows them per root, reviewer tier, repo and model.

With input priced at $15 and output at $75 per million tokens, 20000 input
and 4000 output tokens cost $0.30 + $0.30:

```bash
kbl-tool work spend
# {"total_micros": 1400000,
#  "by_root": {"g3f9a1c0d2b7e4a65": 1400000},
#  "by_review_tier": {"deep": 300000, "fast": 100000},
#  "by_repo": {"github:GetFelix/felix": 1400000},
#  "by_model": {"claude-opus-5-5": {"input": 20000, "output": 4000, "cache_read": 0,
#     "cache_write": 0, "aic_milli": 0, "cost_micros": 600000, "unpriced": false}},
#  "unpriced": []}
```

#### Usage as the claim goes

Usage that reaches the tracker only when a claim ends or asks lets one long
attempt run far past its root's cost cap before anyone hears of it. From
[format 41](upgrades.md#formats) the agent gives `work_progress` (or
`work_extend`) a `usage` in the same shape as **Usage** above: what each model
used since the claim or its last ask, the whole so far. `kbl-mcp` keeps the
latest and sends it with every extension, about every 30 seconds. Being the
whole, a lost extension loses nothing.

- **Logged when it rose, at most once a minute.** The tracker compares each
  count with the highest the claim reported and writes `usage_reported`, its
  own record, only when one rose and the claim's last report is a minute old.
  An idle claim writes nothing, and a busy one about every other extension; a
  report held back is carried by the next one or by the claim's end.
- **Charged as it arrives.** The fold prices the rise with the prices in effect
  then and draws it from the root's budget, with no floor. A repeated or lower
  count charges nothing and lowers nothing: the claim keeps each count's
  highest. A model with no price waits for one as any usage does.
- **The end pays only the rest.** `work_complete`, `work_release`, `work_ask`
  and a prerequisite still report the claim's usage as before. The fold charges
  only the part above what the extensions reported, and the floor less what
  they charged, so a claim that reported as it went pays its floor only if its
  usage came to less. An ask starts the count again, since what follows it
  reports the usage since the ask; a late release after a lapse is not charged
  twice either. A new claim counts from zero.
- **A spent budget ends the claim.** Once the root's cost budget is spent,
  whether by this claim's usage or by other work in the tree, the tracker
  refuses the next extension with `409` and `why: over_budget`, writes
  `released` with reason `over_budget` and the claim's latest usage, and the
  root goes to Needs you as over budget, as a refused create puts it. The try
  is given back, since the work did not fail. `kbl-mcp` tells the agent at its
  next call to stop. A person raises the budget with `budget_set`, and the
  item can be claimed again.

Below format 41 the tracker ignores usage on an extension and never refuses one
for the budget, so the claim's end is charged everything as before.

## The dashboard

The dashboard shows everything before and around
an attempt: what waits on you, where work is piling up, and what the team delivered.
It is the page someone opens first in the morning.

It is laid out like the trackers people already use, so nobody has to learn it.
[usability-test.md](usability-test.md) is the test that checks this with five
people who use Linear or Jira every day.

### Finding your way around

- **Sidebar.** My queue with its count, All work, Metrics, then saved views
  and one entry per source. `[` hides it.
- **List and board.** All work has two layouts of the same items. The board
  shows the stages as columns. The list shows one item per line, grouped by
  stage, tier or source. `Ctrl+B` switches, and a saved view remembers its
  layout.
- **Side panel.** Selecting an item opens it on the right: status, tier,
  assignee and source at the top, then what the item needs and its choices.
  `Esc` closes it.
- **What is happening.** Under the title the panel leads with a **Now**
  sentence: who holds the item, the attempt, how long ago it last wrote and
  the claim-time deadline while it is still ahead (renewals are not recorded), or why it is not moving and who must act. Then
  the actions (accept, tier, take, assign, steer, close), **Linked work** (the
  pull request with its checks, child work such as triage with the answer it
  recorded, what the item waits on and what it holds back), **Activity**
  (the log's records on the item, newest first, with relative times that keep
  moving: claims, notes, each step with its exit code and a folded tail of its
  output, decisions, edits, questions and answers, and how each attempt ended)
  and **Attempts** (how each ended, what it handed off, whether a person
  marked the summary accurate, what it cost, and a link into the Story at that
  attempt's first decision). All of it is read from records the fold already
  applies; nothing is added to the log. A cost is what the fold charged the
  item at that record, so usage with no price yet shows as $0.00 until a price
  arrives. The claim deadline is the one the claim was written with; the fold
  does not see an agent's heartbeats.
- **Story.** An item with a recorded decision shows its story in the side
  panel: the decisions in order across attempts and people, grouped under
  Understand, Reproduce, Cause, Fix and Verify. Each decision shows what the
  agent recorded (the choice, why, so far, the revert check) with the offsets
  of the steps it cites and the edits that carry it out, each one a link to
  the record it names. Flags above it are rules over those records, listed in
  [decision-replay.md](decision-replay.md#claims-checked-against-steps). The
  view reads only recorded fields and generates nothing.
- **Command palette.** `Ctrl+K` (`Cmd+K` on a Mac) lists every action for the
  open item and every place to go, and finds items by number or title. Anything
  that has no key of its own is here.
- **Search and filters.** `/` searches the view. `f` filters by status, tier,
  source, agent, or "waiting on me". Filters show as chips, and a set of
  filters can be saved as a view in the sidebar.
- **Selecting several.** `x` ticks a row and `Shift+j` ticks more. A bar
  appears with the actions the ticked items share, and one action applies to
  all of them.
- **Undo.** Every action changes the view at once and shows a toast with
  Undo (`Ctrl+Z`) for six seconds. If the tracker refuses the write, the
  change is put back and the item says what happened and what to do.
- **Addresses.** The view, the open item and the filters are in the URL, so a
  link opens the same thing for someone else.
- **Loading and empty.** The first read shows placeholder rows in the shape
  of the list. An empty queue says so and points at the board. Filters that
  match nothing offer to clear themselves.
- **Light, dark and density.** Under Display: two themes and comfortable or
  compact rows.

My queue is the only place things arrive. Nothing pops up when a record lands.

### My queue

The landing view. It lists everything that waits on the person looking, which
leaves out items assigned to someone else:

- a question an agent asked, or an item triage found unclear. The card shows
  the options as numbers with the default marked, and a field for any other answer,
- a failure that needs a decision,
- a triage proposal to accept,
- a PR to review, or an approved one to merge.

Items are ordered by how long they have waited, oldest first, with tier as the
tie-break. The Needs you view of the dashboard sorts by the log offset at which
the item began waiting for its present reason, which the fold records on the
item (`waiting_since`), so the order is the same on every page load and after a
restart; items that began waiting at the same record fall back to their id. The count is in the tab title, so it shows without opening the page.
Snoozed and parked items drop out of the count, and come back when the snooze ends or the item waits for a new reason.

Every card is keyboard first, and the keys mean what they mean in Linear,
GitHub and Jira. `?` shows the map in the page.

| Key | What it does | Records |
|---|---|---|
| `Ctrl+K` | Command palette: every action and every place, by name | nothing |
| `/` | Search the view | nothing |
| `?` | Show the key map | nothing |
| `j` `k`, or the arrows | Move | nothing |
| `Enter` | Open the item's story, or go to its note field | nothing |
| `o` | Open the diff or pull request | nothing |
| `x`, `Shift+j`, `Shift+k`, `Ctrl+A` | Select a row, select more, select all | nothing |
| `Ctrl+Enter` | The card's main choice | what that choice records |
| `1` to `9` | The card's numbered choices (table below) | what that choice records |
| `s` | Set status. Lists only the moves a person can make from here, such as snooze, park, close, retry or mark merged | the record of that move |
| `p` | Set tier (on a proposal: edit it before accepting) | `tier_changed` |
| `a` | Assign to yourself or a person of the team, so no agent claims it, or to nobody. Agents come later ([#324](https://github.com/GetFelix/KBL/issues/324)) | `taken`, `reassigned` |
| `h` | Snooze for four hours | `snoozed` |
| `c` | New item, filed in one of the trackers | `imported`, when ingest sees it |
| `f` | Filter | nothing |
| `g` then `i`, `l`, `b`, `m` | Go to My queue, the list, the board, Metrics | nothing |
| `Ctrl+B` | Switch between list and board | nothing |
| `[` | Show or hide the sidebar | nothing |
| `Ctrl+Z` | Undo the last action | takes its records back |
| `Esc` | Close the panel, clear the selection, go back | nothing |

On a Mac, `Ctrl` is `Cmd`.

What only KBL has is not on a letter. Each card shows its own choices as
numbers, so they need no memorising. `Ctrl+Enter` takes the card's main choice: the
first, except on a question, where it sends the default (below). It works from
the note box, not from search or other text fields:

| Card | `1` | `2` | `3` | `4` |
|---|---|---|---|---|
| Triage proposal | Accept: `triaged`, `linked` | Merge into the item it duplicates: `rejected` with the original | Decline: `rejected` | |
| Question | The first option: `answered` | The second option | and so on | The number after the last option goes to the free text field |
| Failure | Retry, with the note if one is typed: `retried`. The tracker refuses a retry after a failed check without a note | Close: `rejected` | | |
| Redo limit reached | Take it yourself: `taken` | Split it: `split` | Close: `rejected` | |
| Blocked | Mark the dependency resolved: `unblocked` | | | |
| Held by an agent | Send the note: `steered` | Stop it: `released` | | |
| Held by you | Release: `released` | | | |
| PR with no reviewer | Ask a person to review it, picked from a list: `review_requested` | Approve: `approved` | Send back with changes: `changes_requested` | Reject: `rejected` |
| PR waiting on you | Approve: `approved` | Send back with changes: `changes_requested` | Reject: `rejected` | |
| PR approved, not merged | Record a merge done upstream: `merge_marked` | Reject: `rejected` | | |

On a question, `Ctrl+Enter` sends what is typed in the free text field, or the
default option if nothing is typed. Marking the agent's summary accurate or
inaccurate (`summary_rated`) and parking an item are buttons on the card and
entries on the palette. In the live dashboard the summary marks are two buttons
per finished attempt in the Story section of the item's panel, reachable with
Tab; they write the record and show the mark once the log carries it.

The letters changed to match other trackers. Someone who knew the old map can
read this once:

| Was | Now |
|---|---|
| `x` reassign | `a` assigns. `x` selects |
| `c` send a PR back | A numbered choice on the PR card. `c` creates |
| `s` snooze | `h` snoozes. `s` sets status |
| `a` accept, approve, answer | `Ctrl+Enter`, or `1`. `a` assigns |
| `t` take it | `a`, then Me |
| `d` reject or close | A numbered choice, and Closed under `s` |
| `g` merge a duplicate | `2` on a triage card. `g` starts a go-to |
| `r` retry or stop, `u` unblock, `v` request a reviewer, `m` record a merge | Numbered choices on their cards |
| `n` note | `Enter` goes to the note field |
| `z` park | `s`, then Parked |
| `+` `-` rate the summary | Buttons on the card, and the palette |
| `y` story | `Enter` |
| `1` `2` `3` views | `g` then `i`, `l`, `b` or `m` |

In the style frame these actions are local. Each one appends a `work.events`
record to a list on the page and the view folds again, so the board is still
a fold of the log and the list shows exactly what would be written. Undo takes
the records back out. Live, the same actions go through the tracker's REST API
and MCP tools. The history is append-only, so the plan for the live
dashboard is to show the change at once and send the write when the undo
toast closes, or at once if the page is closed first.

### Board

The stages, left to right. An item sits in exactly one and moves right as
`work.events` records it.

- **Triage** holds items nobody has accepted yet. An agent that completed the
  item's triage work has attached a proposal: a tier with one line of why,
  dependencies, and a possible duplicate, including one from another tracker.
  You accept, edit or reject it. An item whose triage work nobody has claimed
  yet says so.
- **Needs you** groups failures by cause (tests red, timeout, claim lost, gave
  up) under the agent's last message, next to questions.
- **Blocked** leads with the root blockers: the unfinished items that hold the
  rest, each with "Root blocker, holds up N". Any other blocker says "Holds up
  N". N counts every open item the blocker holds, directly or through a chain,
  and comes from the fold (`holds_up` and `root_blocker` on each item). Selecting any item draws its dependency chain
  across the columns.
- **Ready** is grouped by tier.
- **Held** names the agent and links to its run. You can stop it, send it a
  note, reassign it or take the item.
- **In review** is an agent PR waiting on a person. A card shows the PR, its
  CI state, who it waits on ("waiting on the reviewer", or "changes requested,
  waiting on the author") and how long it has been in the stage. Two states
  have their own badge: "CI green, no reviewer" and "Approved, not merged".
  Both come from the `pr_status` ingest records, through the fold's
  `pr_waits`, so the badge and the tracker cannot disagree. The PR's size,
  its review rounds, and one-click Request review and Open to merge actions
  are not shown yet: `pr_status` does not carry the size or the rounds, and
  the dashboard has no write for a review request or a merge. A failed required check moves the item
  to Needs you with the check's name and a link, unless an agent holds it. A
  redo from there needs a note written since the failure, and from format 4
  ([upgrades](upgrades.md#formats)) it is handed out while the check is
  still red once the item has a note newer than the failure; otherwise it
  waits for a note or for green. The tracker
  never merges. It records the merge it sees. A PR also carries the agent's
  handoff: what it changed, what it checked, what it is unsure of. The
  reviewer can mark the summary accurate or not.
- **Done** is the last day's merges.

Each board column shows its count and a line with its oldest item and the
team's own p50 and p85 for that stage, over finished stays in the last 30
days. Every card shows how long it has been in its stage. The age gets an
amber edge and the words "past p50" past the p50, and a red edge and "past
p85" past the p85. Until a stage has five finished stays, ages are not
coloured and the column says "no history yet". Done has no age.

Where the items come from is a chip in the header: "Sources: 3 new today",
counting the items imported in the last day. Opening it lists each source
with its open items and the last day's arrivals, then each repository a
source cannot read, with its HTTP status; the chip gets an amber edge while
there is one.

**Settings › Sources** (from the sidebar, the command palette, or Manage
sources in the chip) is where a signed-in person controls what comes in. The
Sources tab lists the team's sources a page at a time with their status
(running, paused, or failing when the source stalled), open items, the last
day's arrivals and the last import, and a detail pane for one. Adding sources
goes through an existing connection, is for org admins until person proof
lands, and saves them paused; typed ids or links are checked by core as they
are typed. Rules are a template with per-source overrides or rules of the
source's own, edited in a form per vendor (labels, Jira JQL and components,
Azure DevOps saved query and area paths, priority labels, milestone tiers and
the rest) or as JSON, checked as it is typed by the same `kbl-core` checks the
tracker runs on save. Dry run asks the worker for a check of the rules as they
stand, saved or not, and shows the findings, counts and sample issues. Pause,
resume and remove work on the marked sources after a confirm that names each
with its open items. The Connections tab adds a connection with a `file:` or
`none` secret reference and removes one no source uses; the Templates tab
edits rule templates. Per-source poll times, hook health, a rules history and
request spend per team are not shown yet.

### The review limit

Agents open PRs faster than people review them, and a claim that only adds to
the review pile makes every PR wait longer. So the tracker has a limit on
agent fixes headed for review. At the limit agents stop claiming new fixes.
Triage, answers and reviews carry on, and the Ready column explains why nothing
is moving.

The limit is `KBL_REVIEW_LIMIT` (or `--review-limit`), 3 by default, and 0
turns it off. It counts two things: items in In review (fixes an agent
finished that nobody has closed) and fixes agents hold now that have not
reached In review yet. Counting the held ones keeps a crowd of agents from all
landing in review together. When that sum reaches the limit, `work_next` skips
Ready fixes. It is soft only in that it never blocks triage, questions,
reviews, resumed work or finding fixes. A finding fix is one a review asked for
on a PR. It closes without a review of its own and the PR waits for it, so
pausing it would stop that PR from ever leaving In review. The paused fixes
come back on their own once a merge, a close or a finished hold brings the sum
under the limit. Work an agent already holds is not taken back.

The header says "review full: agents paused, 3/3: 2 in review, 1 in progress"
when the review load is at the limit. The page reads that load from the same
fold function the pause uses, so the two cannot disagree: In review plus the
fixes agents hold, split into its two parts.

There is no evidence behind the default of 3: the research found nothing that
says how many open PRs a reviewer can handle, and "two or three per active
reviewer" was a guess. Pick a number, watch the review column, and change it.

`GET /v1/me` carries each team's limit as `review_limit` (null while the team
is not serving). The dashboard reads it once you sign in, so a viewer who has not signed in sees no limit in the header.

### The footer names the constraint

One sentence at the foot of the page names the stage that is slowest to move
and why, for example "Slowest to move: In review, 6 PRs waiting, 2 with no
reviewer. Oldest 1d 7h, past the team's p85 of 10h." It picks the stage whose
oldest item is furthest past its own p85, and it never blames agents in
general. In Ready it says when review is full and agents are paused. With no
stage past its p85 it says so, and with too little history it says that
instead of guessing.

Not shown yet: the in and out rates beside it, and reporting idle agents with
work ready as a claim path problem. Both need facts the dashboard's fold does
not have.

### Metrics

The third tab is for the team and the flow. It has no per-person number, and
none will be added: ranked individuals turn a measure into a target. Bot
approvals are never counted as review.

- Time in each stage, p50 and p85. The dashboard shows it, with throughput,
  rework, cost per done item and the supervision numbers, from the fold alone;
  see [Flow metrics](flow-metrics.md).
- Time waiting on a human, per merged fix.
- Time to the first human action on My queue and on In review. The tracker
  serves it today, see [Time to first human action](#time-to-first-human-action);
  the dashboard does not draw it yet.
- Trust in summaries: the share of marked summaries a person marked accurate.
  The dashboard's Metrics dialog shows it, see [Summary trust](#summary-trust).
- Throughput against arrivals, and a cumulative flow chart. A band that widens
  is the constraint.
- Blocked time and the items that hold the most up.
- Rework: fixes that needed a second attempt or a second review round,
  reverts within 14 days, and merges after human edits.
- Merged against rejected, by task class.
- Cost per merged fix, with failed attempts counted against it, and human
  minutes per merged fix. Minutes are an estimate.
- Feature spaces: the count of features per team by light, and the counts of feature writes and upstream proposals
  by outcome, as Prometheus series ([metrics.md](metrics.md#tracker)). None names a feature, ruling or person. How
  long a proposal waited for a decider is not published yet: the fold keeps a proposal's offset, not its time.
- Spec editor: linked docs per team by kind, derived edges applied, skipped, omitted and dismissed, link proposals
  by kind and state, how long a link proposal waited for the person who accepted or rejected it (a histogram to read
  p50 and p85 from), and saves of a doc by outcome, as Prometheus series ([metrics.md](metrics.md#tracker)). None
  names a feature, doc, symbol or person. How often a YAML node falls back to Text mode is not counted: the form runs
  in the page and the tracker never sees it.

These come from `work.events` alone. Cost and minutes arrive as `cost` and
`human` records. The numbers are published as they are, not picked.

#### Time to first human action

How long an item waits on a person before a person writes anything about it.
The fold derives it from records that already exist; no new record is written
and no model reads anything.

An item starts waiting when it enters one of these:

- an agent's proposal or triage answer waits to be accepted (`proposal`)
- an agent's question, or triage that found the issue unclear (`question`)
- a failed check, or an attempt that used its tries (`failure`)
- the work is done and its pull request is in review (`review`)
- any other Needs you reason, such as over budget or flagged (`other`)

The wait ends at the first record whose actor is a person on that item: an
answer, an accept, a note, a close. Agent and tracker records do not end it.
A snooze or a park does not either: it only hides the card, so it is not an
action. A wait is one unbroken stretch. If the item stops waiting and later
waits again, that is a second wait and counts twice; a second person record
during the same stretch does not count again. An item that stops waiting
without a person acting (a green check, a close by upstream sync) leaves no
wait at all.

`GET /v1/work/metrics/time-to-human` counts a wait in the window its ending
record falls in. Waits still open are reported as `open`, with the time the
longest began, and are left out of p50 and p90. Percentiles use the nearest
rank. The numbers are for the team whose log is folded; nothing names who
acted. The fold keeps the last 20,000 finished waits; past that the response sets `truncated` for a window that reaches the dropped ones. The waits are not in a state's wire form, so a state restored from that counts only from the first record after it, and `truncated` is true for any window reaching earlier.

#### Handoff beside a finished attempt

The dashboard shows what an attempt handed off next to the item, in the panel and in the Needs you inbox, so
a person can merge, steer or reject without opening the pull request, the log and the checks in turn. It
reads the latest attempt that finished (an accepted `done`) and shows only what the fold took from the log:

- **Summary.** The attempt's last `progress` note, as written. The note is stored inline; one kept in an artifact is not shown.
- **Diff.** Shown as "Logged edits: ..." with a note that it is not the pull request's diff. Files touched and lines added and removed, counted from the `+` and `-` lines of the attempt's
  `edit` hunks. A hunk stored as an artifact is not counted, and the page says "at least". The pull
  request's own diff stats are not recorded, so the figure is what the agent logged, which may differ from the pull request.
- **Pull request and checks.** The item's `pr` as a link, with the checks and the failing check's name from the
  last `pr_status`.
- **Failed steps.** The attempt's `step` records with a nonzero exit code (the first ten, with a count of the rest).
- **Mark.** The standing `summary_rated` mark, and Accurate and Not accurate buttons that write one.

A record the fold refused (a `done` with its own cost on a log at format 8 or above, a mark on a log below 11) counts for
none of it. This is read in the page's fold (`handoffs_json`); no new record kind is added and the format does not change.

#### Summary trust

How often a person who marked an agent's summary marked it accurate. The fold
keeps each finished attempt's latest `summary_rated` mark and when it was
written ([review actions](#review-actions-and-summary-marks)); no new record is
written and no model reads anything.

`GET /v1/work/metrics/summary-trust` counts an attempt in the window its
standing mark was written in. Marking an attempt again moves it to the later
mark's window and its new answer, so an attempt is never counted twice and the
first mark does not linger. A repeat of the standing mark is refused and moves
nothing. Each attempt counts, so a redo's summary is marked and counted apart
from the first attempt's.

- `rated`, `accurate` and `not_accurate` are the marks in the window;
  `accurate_permille` is `accurate` over `rated` in thousandths, and null when
  nothing was rated, so an empty window is never read as 0%.
- `unrated` is the finished attempts nobody has marked as of now. It does not
  follow the window: an attempt has no finish time in the fold, so it is the
  backlog still waiting for a mark.
- `min_sample` is 10. Below it the dashboard shows the counts first, the share
  muted, and says there are too few marks to read a trend from.
- `undated` counts marks a state decoded from its wire form has no time for; they are left out of the
  window. A tracker folding the log reports 0.

The numbers are for the team. There is no breakdown by agent, model or
reviewer, and none will be added: the fold keeps no agent or model per attempt
for a summary, and a per-reviewer figure ranks people, which the Metrics tab
does not do. A team with one reviewer still reveals that person's marks; the
route is for people of the team, who can read the same marks on each item.

[dashboard-research.md](dashboard-research.md) says why each part is there and
how much evidence stands behind it.

The look is fixed in a style frame before anything talks to Felix: `prototype/intake-frame.html`
folds a hand-written `work.events` fixture (three trackers, a blocked chain, items
waiting on a person, held items, PRs in review, two weeks of finished work), a
copy with the review limit reached, and a generated burst of 320 items.
`node scripts/check-intake.mjs` checks them, including that My queue matches
what waits on the viewer, that actions append records, and that the keys above
do what the table says.

**Look.** KBL amber (`#C86A1E` dark, `#A4520F` light, with a lighter step for text on dark
cards) is work in motion and the current selection. A yellower amber (`#FFD04D` dark,
`#6E5F00` light) is for trouble the system handled. In charts that colour means a person
and slate blue means agents. Red is only for a refusal, so red always means
Felix said no. Shapes carry meaning before colour does, so the page reads in greyscale. Inter is for names and labels and
JetBrains Mono for ids, offsets, versions, counts and money. It is dark by default
with a light theme, and `prefers-reduced-motion` turns movement into a single flash.
Rows come in two densities. The layout has no novelties: a sidebar, a list or
a board, and a panel.

![My queue, with a question open](screenshots/ux/queue-dark.png)

![All work as a list, light theme](screenshots/ux/list-light.png)

![All work as a board](screenshots/ux/board-dark.png)

![The command palette](screenshots/ux/palette-dark.png)

![Several items selected, and the undo toast](screenshots/ux/bulk-undo-dark.png)

![Pull requests waiting for review](screenshots/ux/review-states-light.png)

![Metrics](screenshots/dashboard-metrics.png)

`docs/screenshots/ux/` has every view and state in both themes.
`node scripts/shoot-intake.mjs docs/screenshots` takes them again.

## Where Felix stops

- **Queries over the graph live in the tracker's fold.** "What does this
  block", "everything waiting on a person" and the board's filters are
  answered from the tracker's in-memory projection of `work.events`, rebuilt
  on start. That is fine for thousands of items. If the queue needs ad hoc
  queries or grows past what a fold rebuilds quickly, the projection moves to
  Postgres and `work.events` stays the record.
- **Dependency cycles are the tracker's check.** `work_link` refuses an edge
  that closes a cycle. Felix has no view of the graph.

## Risks

- **The tracker becomes a dependency of the daily bug loop.** Felix is alpha,
  and 0.8 replaces its replication engine. Run the tracker on a single broker
  until 0.8 settles, and keep an export of `work.events`, so an outage stops
  the board but loses nothing.
- **Gaps it hits.** Gap 1 (max attempts is broker-wide) matters more here: an
  item that keeps failing should go to a person after two attempts. Gap 8
  means the tracker, like `kbl-mcp`, is Rust. Gaps 5 to 7 limit the viewer
  as they do for runs.

## Order

M2 and M3 in the [build order](design.md#build-order): GitHub ingest,
`work_next` and the ready tiers, then triage and augmentation as work kinds and dependencies, then Claude Code
working `agent-ok` issues. The dashboard goes live in M4. ADO and Jira ingest come
after GitHub.

The first source is GetFelix/felix. Only issues labelled `agent-ok` are
imported as claimable, and replication and storage safety work stays out. An
agent works in its own worktree and opens a pull request, which goes through
the same review and CI as any other. The tracker never merges.

## Why the ready groups are durable

The tracker sets the ready groups' claims to durable on every start, so a group made by an older KBL is switched too. An agent that claimed an item must not see it handed to someone else after a failover, and Felix's leader-held claims live in the leader's memory, so a new leader would give the item out again. Felix 0.8 gives a group nobody configured leader-held claims, so the setting is not optional. The tracker reads it back after setting it and refuses to start if the broker kept anything else. Setting claims needs `group.manage`, which the tracker gets through its `ns.manage` grant on the team's namespace.
