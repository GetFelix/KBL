# How KBL works

The [README](../README.md) says what KBL is and how to start it. This page is the longer tour: what KBL proves
about Felix, what you can do with it, how a piece of work moves through it, and where each milestone stands.

The name comes from Kanban By Log, but the board is only the view. Underneath, KBL is a work scheduler on an event
log: exactly one holder per attempt, priorities and dependencies, budgets, and a record you can audit and replay.
What we are proving now is the supervision claim, measured: see [the supervision plan](design/supervision.md).

KBL is not agentic. The tracker, `kbl-mcp` and the dashboard make no model calls and generate no text.
Triage, gathering context, splitting, answering questions and fixing are all work items that an agent or a
person completes.

![An item's panel: what happens next, the actions, and each attempt with its pull request, checks and steps](screenshots/app-item.png)

![A feature's spec in the editor, with the decisions each section names beside the text](screenshots/app-spec.png)

<p><img src="screenshots/app-phone.png" alt="Home on a phone" width="260"></p>

<sub>The app in [`app/`](../app/), built for the web with its demo log (`dx build --platform web --features fixture`), in the
specimen-dark theme. The [quick start](../README.md#quick-start) runs it against a real tracker.</sub>

## What it shows about Felix

[felix-arena](https://github.com/GetFelix/felix-arena) uses a log as a live feed and a replay,
[felix-metro](https://github.com/GetFelix/felix-metro) seeks back through a long history, and
[felix-blocks](https://github.com/GetFelix/felix-blocks) is keyed state with many writers. KBL puts them to
work on a backlog that never ends:

- **Each piece of work is claimed once, even when agents die.** A consumer group hands an item to one agent and gives it to another when the first stops answering. Felix dead-letters a delivery that is handed out too many times; the tracker publishes a new record for the Ready item, so the item is not lost. Work items have no attempt cap there: a failing item uses its tries (two claims), then waits in Needs you for a person.
- **People and agents don't overwrite each other.** Items are keys written with `cache_put_if` at the version read, so a stale write is refused.
- **One log is the record.** `work.events` holds every import, claim, decision and refusal in order, with the broker's record of who wrote it. The queue, an item's history and the replay are folds of it.
- **Budgets hold under a race.** A root's budget only decreases, and a create over it is refused.
- **Spend is usage, priced by the tracker.** Agents report the tokens or AI credits each model used; people keep the price table, and a model with no price is charged the floor until it gets one. `kbl-tool prices import --default` loads a dated starting table ([cost and spend](work-tracker.md#cost-and-spend)).
- **Agents stay in their lane.** Each agent has its own token and reaches work only through the tracker, which is the only writer of `work.events`, the ready streams and the item keys.

## What you will be able to do

- Bring bugs in from GitHub, Azure DevOps or Jira once each, and add your own work
- See the queue: what needs you, what agents hold, what waits on what
- Let any MCP host (Claude Code, the Claude Agent SDK, another vendor's) ask for the next item it can start, through `kbl-mcp`
- Let agents triage, split and add context as work they claim, with children bounded by a budget per root
- Accept, edit or reject an agent's proposal, or answer its question, from the dashboard
- Read items and an item's history, and move an item into or out of Needs you, from the dashboard or through the tracker's REST API with your own token
- Open a fix's decision replay: scrub through what the agent decided, with the fields it recorded and the steps behind them
- Redo from a past decision as new work, with your note, without touching the first attempt

## Felix features it uses

| Need | Felix feature |
|---|---|
| Handing each item to one agent | A consumer group: per-record ack, visibility timeout, claim extension, max attempts and dead letters |
| Priority | A ready stream per tier, polled in order |
| Items, edges, context and budgets | A log-backed cache with conditional writes (`cache_put_if`, `cache_delete_if`) |
| Importing an upstream bug once | `cache_put_if` on the upstream id, absent only |
| The record | A durable stream (`work.events`) with the publisher recorded, range reads, subscribe from an offset |
| What each principal may write | RBAC, down to a cache key prefix |
| The browser dashboard | [felix-gateway](https://github.com/GetFelix/felix-gateway) |

Some of this is not yet reachable the way the design wants. The design lists
it under "Felix gaps", and each one has an issue labelled
[`felix-gap`](https://github.com/GetFelix/KBL/labels/felix-gap).

## How a piece of work moves

Bugs come in as roots from GitHub, Azure DevOps or Jira, and from people. An ingest worker writes each upstream
id once and posts one triage item and one augment item for it. The agent that claims the triage item answers
it with `work_triage` (a tier and why, a duplicate, dependencies, related items, a split, or what is unclear), and a person accepts or edits that
proposal; the dependencies, related items and split are advice a person acts on. A related item is scheduled alongside and never blocks; only a dependency does. Work the item needs from another repo is
different: the triaging agent posts it as a prerequisite, and the item waits on it before anyone builds. A dependency can sit in any repo or source,
and the board names where each blocker lives (its repo, else its source) when it differs from the row's repo. An item becomes claimable when its last
dependency is done: the tracker folds `work.events` and publishes it to a ready stream for its priority tier.

A failed check that matches the team's [flake list](work-tracker.md#known-flaky-checks) is re-run once by ingest before it becomes work; a green re-run never reaches Needs you, and each entry counts its hits. A check that stays red becomes a `fix_check` item with the end of the job's log, which an agent claims and pushes to the same pull request; after the team's `auto_fix_tries` (default 1) it goes to a person as before ([failed checks become fix work](work-tracker.md#failed-checks-become-fix-work)). When a followed repo's default branch goes red, one `fix_main` item opens with the merges since the last green as suspects, and green closes it ([a red default branch becomes fix work](work-tracker.md#a-red-default-branch-becomes-fix-work)). An agent's pull request that conflicts with its base opens one `update_branch` item to merge the default branch in, and a check that fails after the base moved on a head that was green is tagged `semantic_conflict` on its `fix_check`; both close when the request is mergeable and green ([a stalled pull request becomes update work](work-tracker.md#a-stalled-pull-request-becomes-update-work)).

Each agent runs `kbl-mcp` with its own token, and every work tool calls the tracker. `work_next` asks the
tracker for the highest-priority ready item: the tracker claims it from the ready streams' consumer group as a
member named after the agent and logs the claim in the same step. Roots take turns in a tier, `work_next` can be narrowed by kind, tier, repo, excluded roots, milestone, label, type, area or size, and `work_peek` lists what it would hand out next without claiming. Both skip an item a person blocked until a time or on a named resource (`block_item`, `lift_block`, and `lift_resource` for every block on one named resource; [work tracker](work-tracker.md#blocking-an-item)). An item can need something only some agents have (`needs`, set by triage, a person or an intake rule); an agent passes `capabilities` on `work_next` and `work_peek` and is handed only work it can do ([work tracker](work-tracker.md#what-the-work-needs-and-what-an-agent-can-do)). A person can relate two items (`relate_items`; [work tracker](work-tracker.md#related-items)) so they are scheduled together, and neither waits on the other. `kbl-mcp` extends the claim every 30
seconds while the agent works, and `work_complete`, `work_release` or giving up ends it. A dead agent stops
extending, so its claim lapses and the item goes to another agent. An item has one holder at a time: a release
that lands while the item is being handed on does not cost the next agent its claim. An agent adds children only under an item it holds (`split`, `augment`,
`question` or `test`), within a budget per root. Anything else it finds is a proposal a person accepts. An agent can have at most 16 proposals waiting at once, 8 from one root.

While it works, the agent records `decide` (what it chose and why, with the phase, a running summary and the
steps it rests on), `record_step` and `edit`, committing its work before each decision. Known secret shapes in
what it reports, such as a token in a command's output, are replaced with `[redacted]` before anything is written,
and so are those in a person's note or answer. A secret with no known shape, such as an AWS secret access key, gets
through, as do quoted assignments (`TOKEN="..."`, `"token": "..."`), `password=` and `Bearer` with two spaces or a
tab: the shapes are kept strict because a cut that hits ordinary text loses it from the record for good.
A person's note or review comment on an item is a `human_input` (`POST /v1/work/note`). The dashboard folds these
into the story of a fix and its replay.
A redo from a past decision is a new attempt that starts from that decision's recorded summary and a
reviewer's note, so the first attempt stays as it happened.

The tracker validates every call and does the Felix writes itself, so an agent never writes the work streams or
keys directly. [docs/work-tracker.md](work-tracker.md) and [docs/decision-replay.md](decision-replay.md)
have the details.

## Status

M0, M1 and M2 are done: the task tools, the tracker with ingest, ready tiers and the work tools, and the
dashboard and replay. The current focus is supervision: the human and provenance experience, then a measured experiment
([plan](design/supervision.md)). Scale work (more sources, many agents) waits on its result.

| M | Milestone | Proves |
|---|---|---|
| 0 | The dashboard and the decision replay, locked: style frames drawn from hand-written fixtures | They read well before Felix is involved |
| 1 | Tasks through Felix: `core`, the dev stack, `kbl-tool`, `kbl-mcp` task tools, scripted planner and workers | Demonstrations 1 and 2 |
| 2 | The tracker: GitHub ingest, items and dependencies, ready tiers, `work_next` and the rest of the work tools, triage and augmentation as claimable work | Real issues become claimable work, once each, and people and agents never overwrite each other (demonstration 3) |
| 3 | Real work: Claude Code claims `agent-ok` issues through `kbl-mcp` and opens pull requests | Agents produce reviewed, merged fixes |
| 4 | The dashboard, live, and more sources (My queue, Board, Metrics) with the review limit, and its results: arrival and completion, time waiting on a human, merge rate, cost and human minutes per fix | Anyone can see the queue and what it delivered |
| 5 | Shared state (closed, superseded by KBL: the swarm demo was removed) | Nothing |
| 6 | The reference worker (`kbl-run`): a model API, artifacts, spend and rate limits | Agent-created work stays inside its budget (demonstration 4) |
| 7 | Decision replay, live: the fold, the dashboard on felix-gateway, scrub and follow | The log is a complete record that replays, and a fix's decisions read back with no hindsight (demonstrations 5 and 6) |
| 8 | A hostile agent stays bounded: grants and an injected agent held to its budget | A prompt-injected agent cannot escape its budget or grants (demonstration 8) |
| 9 | Any host, at scale: the Agent SDK as a host, 50 agents, broker restart and failover | Any MCP host can take work (demonstration 7), and it holds under loss |
| 10 | Self-hosting: `kbl-mcp` releases, compose, a quick start | Anyone can run it |

[`core`](../core/) has the record formats and names (including the `org.events` records for [teams](design.md#teams), not served yet), [`dashboard/`](../dashboard/) follows `work.events` through felix-gateway and folds it with `core` as WebAssembly, `kbl-tool` [creates a run](dev-stack.md#creating-a-run),
and [`kbl-mcp`](agents.md) gives an MCP host the [task tools](agents.md#the-task-tools). The dashboard
is described in [docs/work-tracker.md](work-tracker.md) and [docs/dashboard-research.md](dashboard-research.md).
Records on `work.events` carry a format, so a newer build can take over a running log, and an older build
(from this one on) stops at a record it cannot read instead of misreading it: [docs/upgrades.md](upgrades.md) has the upgrade order. The plan is in [docs/design.md](design.md) and the work is tracked in
[milestones](https://github.com/GetFelix/KBL/milestones).
