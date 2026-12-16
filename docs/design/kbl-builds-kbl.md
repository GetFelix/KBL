# KBL builds KBL: a usability milestone

**Proposal:** Make KBL usable for its own everyday development and for work across multiple repositories
before expanding the platform or running the [supervision experiment](supervision-experiment.md)
([#390](https://github.com/GetFelix/KBL/issues/390)). Measuring how much work one engineer can supervise
is less meaningful while routine tasks still require manual orchestration outside KBL.

The first end-to-end workflow to get right is:

> Select KBL, see only KBL work, start a skilled KBL agent, receive and answer its questions, review its
> pull request, and see the work completed.

### Why this milestone comes first

The operator's first experience was a combined queue with no obvious way to say "work on KBL only."
Starting an agent meant trusting it to pick the right work and knowing how to intervene if it didn't.
Questions went unanswered, and there was no repeatable procedure for an agent to follow. These failures
compound: if the queue mixes repositories and the worker is silent, the operator has to reconstruct
whether the worker is idle, working elsewhere, waiting for a decision or no longer running.

The goal is to replace that investigation with three actions: **choose a project, delegate a bounded
piece of work, and resolve exceptions**. A person still decides what to admit, answers ambiguous
product questions and reviews changes. KBL coordinates those decisions; it doesn't need to run a model
in the tracker or dashboard. The [supervision plan](supervision.md) describes why this division matters.

This is a proposal, not a description of shipped behavior. The observations below come from operator
feedback, the linked implementation and existing issue reports, not a hands-on audit of every screen.
The first release targets one operator, a local installation, GitHub and two independent repositories.
It does not require a new tenancy model, multi-repository projects, unattended merging or a new editor.

## 1. What's missing

The scheduler and tracker already support much of this workflow. The gap is between what KBL can do and
what an operator or agent can reliably accomplish without knowing how the pieces fit together.

| Area | Current state | What's needed |
|---|---|---|
| Project isolation | Repository filters exist in the scheduler | A project workspace throughout the product |
| Agent management | The supervisor supports pinned work filters | Start, monitor and stop agents within a project |
| Agent skills | Launch profiles contain basic prompts | Purpose-built skills for each engineering activity |
| Intake | Admission rules have consequential but unclear defaults | Predictable onboarding and explanations of what happens next |
| Human decisions | The tracker supports questions and answers | A prominent, reliable decision inbox |
| Dashboard | Many individual views and capabilities | Coherent, task-oriented navigation |
| Specs and design | Artifact editing and PR-based publishing exist | A validated authoring-to-implementation workflow |
| Persistence | The quickstart is explicitly ephemeral | A durable everyday development environment |
| Feedback | Extensive event history and metrics | Explanations of what is happening, why and what to do next |

For example, [#596](https://github.com/GetFelix/KBL/issues/596) reports that 93 KBL issues were imported
while an entire supervisor pool sat idle. The default `propose` mode left them waiting for a person without
queuing agent work. Changing the rule later didn't revisit those issues. The product should explain the
consequences before import, show the affected items afterward and offer a way to recover.

### How an issue becomes work today

1. A source rule selects upstream issues. Ingest records an issue as a root. A **root** groups the
   original request and its descendant work; it is not necessarily something a worker can claim.
2. With `propose`, a person must act first. With `admit` and normal triage, ingest queues triage
   and augmentation work. With `admit` and `triage: skip`, a well-specified issue can go straight to
   implementation. See [ingest setup](../ingest-setup.md).
3. The tracker considers readiness, dependencies, assignments, filters and agent capabilities.
   `work_peek` previews eligible work. `work_next` can return an existing hold or claim a new item.
   A **claim** gives one worker the current attempt, not permanent ownership of the issue.
4. The worker reports progress, asks for a decision, releases the item or completes its work. A PR can
   still need review, repairs or merging after an implementation attempt ends.
5. The dashboard reconstructs state from the event log. It must distinguish an imported issue, a
   claimable task, a running attempt and a delivered change. They have different counts and owners.

### First-run experience

In **Add project**, select `GetFelix/KBL`, configure the issue selector, then choose **Review imports
myself** or **Let agents triage**. Explain whether the choice schedules agents. Keep skipping triage
an explicit advanced choice. Preview the matching issues before confirming; distinguish an empty result
from a failed or incomplete sync. Show the last successful sync and a link to the source rule.

For the #596 case, show "93 issues waiting for your review; 0 tasks ready" rather than "93 issues"
next to an idle pool. Offer **Queue triage for existing issues** separately from changing the rule for
future imports. Preview the open, unaccepted roots without children, recheck eligibility on write and
reuse ingest's deterministic child IDs. A retry must not create duplicate work or undo a decision made
after the preview. Report created, skipped and failed counts with links to affected roots.

## 2. Make projects the organizing principle

Start with one GitHub repository per project. Allow for grouping related repositories later without making
that a prerequisite for the first usable workflow.

```text
KBL
|
+-- All projects
+-- My inbox                         7
|
+-- Projects
|   +-- KBL
|   +-- Felix
|   +-- Other project
|
+-- Settings

    KBL / Overview
    --------------------------------------------------------
    Overview   Work   Features   Specs   Agents   Activity

    Needs you       In progress       Ready
        3                4              18

    [ New work ]  [ New feature ]  [ Start agents ]
```

Selecting KBL should scope the work queue, board, search, activity, features, specifications, designs,
agent pools, eligible work, questions, proposals, decisions, costs and delivery metrics. Keep an explicit
all-projects view and a personal inbox for cross-project supervision.

Project selection must do more than filter the dashboard. Carry the scope through scheduling, worker
configuration, checkout and completion. An agent with an empty project queue should stay idle rather
than silently taking work from another project.

The [supervisor](supervise.md) already propagates `KBL_WORK_FILTER`, and the
[MCP work client](../../mcp/src/work.rs) applies pinned filters to `work_next` and `work_peek`. Reuse that
routing mechanism, but don't treat a client-side filter as an enforcement boundary. Verify scope across
the entire claim lifecycle, including resumed work and worker restarts.

### Project identity and dashboard state

Use the current team plus the source provider and canonical repository name as the initial project
key, for example `kbl / github / GetFelix/KBL`. Derive it from the tracked target, not the issue title,
checkout directory or display name. A source rule answers "what should we import?", a project answers
"where are we working?", and a feature groups related work within that context. Two rules importing
the same repository should not make two projects.

| Data | Proposed scope rule |
|---|---|
| Root and child items | Resolve the effective target using the same ancestry semantics as `work_context`; include children without their own repo. |
| Cross-project prerequisites | Show the other project's name, status and link on the blocked item. Don't count or claim the prerequisite as local work. |
| Features and documents | Use the owning feature's target for navigation. Label external document references with their actual repo. |
| Workers and costs | Attribute idle workers to their launch project and attempt usage to the item's project, not the currently visible tab. |
| Missing or ambiguous target | Show under **Unassigned** in the global view. Never infer a target from the last selected project. |

The current [shell](../../dashboard/src/ui/shell.ts) opens sidebar views with cleared filters, and
[view encoding](../../dashboard/src/views.ts) treats Home differently from lists. A repo facet alone
will therefore not preserve project context. Add a separate scope to `ViewState` and `AddressState`
in [state.ts](../../dashboard/src/state.ts). A proposed address within a team is
`?project=github%3AGetFelix%2FKBL&view=inbox`. Preserve scope through Home, saved views, refresh,
browser history and links copied to another tab. A saved filter can narrow scope, never widen it.

Apply scope before computing counts, facets, grouping, search results and bulk-action targets. Keep
the underlying team log intact so a dependency in Felix can still explain a KBL blocker. On switching
projects, clear marked rows and open item actions, discard stale responses for the previous project
and preserve unsaved editor text under its original document key. A removed project link should show
**Project unavailable**, not silently open all work. Require an explicit project for launches from
the global view.

### From Start agents to a running worker

The [Workers dialog](../../dashboard/src/ui/workers-view.ts) groups workers by supervisor and exposes
stop controls. The [MCP supervisor](../../mcp/src/supervise.rs) owns one `Mutex<Pool>`; `start` sets
that pool's target, filter, profile and model before topping it up. Calling it again with Felix is not
the same as creating an independent Felix pool. A project switch must never retarget a running pool.

For the first version, use a distinct supervisor identity and state directory per project. This reuses
the one-pool implementation instead of introducing a multi-pool scheduler. The missing connection is a
way for a dashboard action to reach the correct running supervisor:

1. Show project, worker count, allowed profile, work kinds, eligible item preview and checkout location.
   Use the same eligibility inputs for preview and launch. A preview is not a reservation.
2. Have the tracker accept a project-scoped start request from an authorized operator. Record a request
   ID, target supervisor and desired count. Let the registered local supervisor acknowledge it and apply
   the existing `supervise_start` operation. Don't send arbitrary shell commands from the browser.
3. For KBL, the effective MCP input for two workers is
   `{"count":2,"filter":{"repo":"GetFelix/KBL"}}`. Derive the repo from the project binding. Validate
   the team and provider separately; a repo string alone doesn't identify them. Reject ambiguous
   bindings rather than broadening the filter.
4. Show **Requested**, **Acknowledged**, then actual live and busy counts. A target of two with no
   eligible work is **Waiting for work (0/2 live)**, not two running workers. If the supervisor is
   offline, say so. Replaying a request ID must not start extra workers.
5. Give each worker an isolated worktree and branch based on the configured repository. Verify the
   checkout target before editing. Preserve uncommitted work on failure and expose its location for
   recovery. Stop and replacement actions must apply only to that project's supervisor.

### Claim and restart invariants

In [`claim_loop`](../../tracker/src/tracker.rs), filtered claims require log format 15 or newer.
`resume_recover` and `resumed` run before `try_assigned` and `try_claim`; the latter two take the
filter, while `resumed` doesn't take it as an argument. Testing only a fresh filtered claim would miss
the case where a worker name is reused with a different project.

- Bind supervised worker identities to a project at registration. The tracker should check that binding
  for preview, assignment, fresh claim and recovery. An omitted filter must not turn a bound worker
  into a global worker. Keep explicit unscoped operation separate for existing clients.
- When an existing hold conflicts with a proposed project, refuse the switch and show the original
  project and item. Let the original attempt finish, release or expire through the normal lifecycle.
  Never silently drop the hold or hand the worker a second claim.
- If the tracker returns `needs_format_15`, explain the upgrade requirement before starting the pool.
  Never retry without the filter. On completion, verify the current attempt and the target repository
  of any submitted PR, not just the project shown in the UI.

## 3. Give agents engineering skills

One of the [example launch profiles](../supervise-profiles.md) tells the agent:

> Take work with the kbl work_next tool and do it, until it hands you none.

That leaves the model to discover the workflow, interpret KBL's semantics and decide what constitutes
finished work. Build a versioned, vendor-neutral skill library instead.

| Skill | Responsibility |
|---|---|
| `kbl-worker` | Claim work, understand context, report progress and manage the work lifecycle |
| `kbl-triage` | Investigate issues, assess readiness, identify ambiguity and recommend disposition |
| `kbl-investigate` | Explore the codebase, reproduce problems and gather evidence |
| `kbl-plan` | Decompose features into independently executable work with explicit dependencies |
| `kbl-spec` | Write and refine requirements, acceptance criteria and scenarios |
| `kbl-design` | Produce technical designs grounded in the existing architecture |
| `kbl-implement` | Make changes, validate them and create a reviewable PR |
| `kbl-review` | Review changes against requirements, design and repository conventions |
| `kbl-repair` | Address failed checks, review feedback and integration problems |
| `kbl-escalate` | Ask useful questions, provide recommendations and preserve context for resumption |

Supply the appropriate skills automatically based on the work claimed. Combine them with repository-specific
instructions for building, testing, architecture and contribution requirements. Agents shouldn't have to
discover that a skill exists or decide whether to load it.

### Define what good work looks like

An implementation agent should:

1. Read the issue, specification, design, prior decisions and acceptance criteria.
2. Investigate the relevant implementation.
3. Identify decisions that genuinely require human input.
4. Implement the smallest complete solution.
5. Run the appropriate checks.
6. Review its changes against the acceptance criteria.
7. Open a PR and attach evidence.
8. Report the outcome to KBL.

Where possible, enforce completion requirements mechanically rather than relying on prompts alone.

### Deliver skills at the point of work

KBL isn't starting from a blank prompt. The [tracker](../../tracker/src/tracker.rs) already adds
`ASK_IN_KBL` to `work_next` replies and includes applicable `rules` on claims. Repository rules can
carry text, checks and versions. Keep those as the source of project conventions. A skill describes
**how to perform a kind of work**; it should not duplicate a repository's build instructions.

Ship `kbl-worker` and `kbl-escalate` with every supervised launch. Have the MCP client attach the
matching work procedure to each successful claim, including resumed claims. This avoids depending on
one vendor's skill discovery or assuming that a long-lived worker only does one kind of work. Record
the procedure name and revision alongside the attempt so a bad outcome can be reproduced. Start with
the following dispatch table, not ten independent launch profiles:

| Claimed work | Procedure and required result |
|---|---|
| `triage` | Read the root, inspect relevant code and use `work_triage` to propose scope, size, priority and dependencies, or identify a specific ambiguity. Don't implement the fix. |
| `augment` | Gather reproducible evidence and add it through `work_context`. Distinguish observations from hypotheses. |
| `fix` | Read the active rules and decisions, report a plan and branch, implement, run applicable checks and link the PR. |
| `fix_check` or `update_branch` | Identify the existing PR and current head. Repair that branch and report the new evidence rather than opening a second PR. |
| `review` | Check out the request's head away from the author's tree, read it against the item, rules and rulings, run the checks, and record each problem with `work_finding`. A final review ends with `work_verdict`. Never push. |
| `fix_main` | Reproduce the red default branch, find the cause among the suspects, and open one PR that turns the check green. |
| `spec_update` | Write the committed ruling into the spec as a PR, without reopening it. |
| `rework` | Bring the stale item in line with the current rulings, keeping what still holds. |
| `analysis` | Read the feature through `work_docs` and propose links with `work_propose_link`. |
| `retro` | Read the repo's failure signals through `work_context` and its rules through `work_rules`, find the one cause they share, and propose the smallest rules, check or procedure change with `work_retro_propose`, citing the signals. Propose nothing when they share no cause. Never change the repo. |
| `split` | Post live children with `work_post` and their order with `work_link`. No branch. |
| `question`, `test`, `resume` | Answer with `work_answer`; add tests that fail without the change; carry on from an answer and `so_far`. |

Limit the pilot pool to supported kinds. Show excluded work in the project overview with the missing
procedure or capability. If a required procedure cannot load, report the configuration failure and
pause replacement launches instead of spending the item's retry budget on identical failures.

### Example: a KBL worker fixes the admission screen

1. `work_next` hands the worker a `fix` under the imported source issue. Read `work_context` for the
   inherited issue, intake, target and previous answers. Check that the target is `github / GetFelix/KBL`
   and the worktree matches. If the item is already in progress, locate the recorded branch or PR first.
2. Read [CONTRIBUTING.md](../../CONTRIBUTING.md), the claim's rules and the acceptance criteria. Inspect
   [sources-view.ts](../../dashboard/src/ui/sources-view.ts) and the rule handling before deciding whether
   the change is presentation-only or needs tracker changes.
3. Use `work_progress` to record the plan and branch. If the issue doesn't say whether old imports
   should be admitted automatically, ask through KBL before changing their state. Include the number
   affected and the risk of scheduling work the operator had deliberately held back.
4. After an answer, re-read the current source state. Implement the agreed behavior, include a focused
   regression case and record each relevant check's command and result. Follow the repository's
   changelog convention. A check not run is not a pass.
5. Record the PR via `work_progress`, then use `work_complete` with the required result and usage.
   Show **PR open** separately from **Merged**. If the claim has ended, stop writing and let the
   current holder reconcile the branch rather than publishing a competing change.

For the pilot, check that implementation work has a matching PR or an explicit reviewed reason no
change was needed. Triage and augmentation should not require PRs. A failed check should remain visible
with the responsible follow-up, not disappear behind a generic "completed" badge.

## 4. Close the human-agent feedback loop

After an hour away, an operator should immediately see what needs attention, what finished, what's
blocked and why, what went wrong and what to start next. Make the inbox the primary surface for human
decisions rather than another representation of the entire queue.

```text
KBL / Needs you                                     3

QUESTION                                  Blocking 4 items
Project-scoped agent pools

Should an agent be allowed to claim work from another
project when its own queue is empty?

Recommendation: No. Keep project boundaries explicit.

[ Keep isolated ]  [ Allow fallback ]  [ Write answer ]

View context | View investigation | View affected work
```

Every question should have an owner, context, recommendation, age and visible consequences. Answering it
should return the affected work to execution when other blockers are clear, with the answer available to
the next agent. Build on [`work_ask` and the tracker](../work-tracker.md#questions-with-choices). Treat
[inline answers](https://github.com/GetFelix/KBL/issues/520) as a core workflow, not a dashboard extra.

Make silent failures visible:

- An idle agent should explain why it has no eligible work.
- A blocked item should explain what would unblock it.
- A failed worker should expose its last meaningful activity.
- An unanswered question should become more prominent as it ages.
- An imported issue that isn't eligible for processing should say why.

### Decision lifecycle and failure handling

Use [the tracker's format 14+ behavior](../work-tracker.md#questions-and-waits-free-the-agent) for the
pilot. A plain answer requeues the **original item** with context. It does not create the separate
`resume` child described by the older protocol. This distinction matters for counts, links and retries.

| Step | Tracker or worker behavior | Operator-visible result |
|---|---|---|
| Ask | Record progress, then call `work_ask` with a specific question, options and an optional recommendation. The claim ends without consuming a try. | One open decision in the project and global inboxes, with the same question ID. |
| Wait | The original worker can take other work. Do not poll a private chat or keep writing against the old attempt. | The item says **Waiting for you**, even if that worker exits. |
| Answer | Submit either `chosen` or free text. Require an explicit user action; don't let an empty form silently select the protocol default. | Keep the decision visible until the write is acknowledged. On failure retain the typed answer. |
| Reclaim | An eligible worker reads `question` and `answer` from `work_context`, checks previous progress and re-evaluates outstanding dependencies. | Show **Answered, waiting for worker**, then the new holder and attempt. |
| Redirect | An answer with `moves_to` creates a prerequisite proposal in the other repository. | Link the proposal and explain why the original item is still waiting. |

Two open tabs may answer the same question. On a duplicate refusal, refresh the decision and show the
recorded answer instead of retrying or overwriting it. If no individual owner can be resolved, keep
the decision visible in the team's inbox. Mark it overdue without automatically accepting a default.
For an external outage, use `work_release` with `why: waits_on_outside` and a reason; show the flagged
item separately from questions with choices. A failed attempt and a deliberate wait are not equivalent.

### Explain why nothing is moving

On the project overview, show the last sync time and a breakdown from source to worker. Each count
should open the corresponding items. Diagnose in order, so a person doesn't start more agents to fix
an admission problem:

| Observation | Explanation and next action |
|---|---|
| Sync failed or hasn't completed | Show the source error or pending sync; don't claim there are zero matching issues. |
| Imports exist but no tasks were queued | Show the admission mode and link to pending decisions or the triage preview. |
| Tasks exist but none are ready | Group by dependency, human decision, time or resource block; link to the blocker. |
| Ready tasks exist but none match | Compare the worker's project, kinds and capabilities with the ready set. Show the first unmet constraint. |
| Eligible work exists but no worker starts | Distinguish supervisor offline, worker cap, paused pool and launch failure. Show the latest acknowledgement or failure. |
| Worker is live but progress is stale | Show last heartbeat, last progress and claim state separately. A heartbeat alone isn't evidence of progress. |

Use the tracker's eligibility logic for the explanation rather than maintaining a second scheduler in
the dashboard. If a reason isn't available, say which signal is missing instead of guessing.

## 5. Validate the spec and design experience

The editor hasn't been evaluated hands-on in this assessment. Exercise the existing
[editor](../../dashboard/src/doc-editor.ts) and [publishing design](spec-editor.md) before deciding
whether anything needs rewriting. Evaluate them as part of a complete engineering workflow:

```text
Idea -> Requirements -> Specification -> Technical design -> Human review
     -> Work decomposition -> Implementation -> Verification -> Delivery
```

Support both human-authored and agent-authored documents with comfortable Markdown editing and preview,
reliable draft recovery, explicit save status and agent proposals that can be reviewed as diffs. Attach
questions and decisions to the relevant requirements. Trace requirements to work items and PRs, and make
it clear what happens when a specification changes after implementation begins.

Prioritize this workflow over additional modeling surfaces, diagrams or code graphs.

### Walkthrough: specify project-scoped agent pools

Use an actual feature instead of evaluating the editor against a sample document. Link a spec and a
design in the KBL repository. Give the spec a testable requirement: **A KBL worker with an empty queue
must not claim a ready Felix item.** In the design, describe the worker binding and restart behavior.
Link the implementation and regression-test items to the relevant sections using the existing
[document relationships](../../dashboard/src/feature-docs.ts).

1. Edit Markdown, preview it, navigate away and return. Reload the tab and verify the same draft
   returns for the same person, document and base commit. The [current draft](../../dashboard/src/doc-editor.ts)
   uses `sessionStorage`; closing the tab is not durable recovery. Warn before loss and make it clear
   whether the text exists only in this tab.
2. Save to a new PR, edit again and update that PR. Label **Draft in this tab**, **Save pending**,
   **PR open** and **Published at commit** separately. Reuse `savePlan` and `saveState`. A successful
   request is not proof that the default branch contains the change.
3. Change the base elsewhere and try to save from a stale tab. Preserve the local text, show the
   conflicting revision and allow comparison before retry. Repeat with no write grant and a failed
   save. The operator should never need to retype the spec.
4. After publication, give the implementing worker the accepted revision and rulings. Change the
   requirement while the worker holds the item. Show the diff and flag affected items for review;
   don't silently substitute an unapproved draft or discard unrelated progress.
5. Starting from the published requirement, find the work item, PR, regression evidence and delivery
   state. Starting from the PR, find the decision that justified the behavior. Record each missing link.

## 6. Make KBL a daily-use environment

The [quickstart](../../README.md#quick-start) doesn't retain data between starts. Everyday development needs:

- Persistent state across restarts and upgrades.
- Straightforward startup, shutdown and recovery.
- Project onboarding directly from the dashboard.
- Agent configuration without hand-editing multiple configuration files.
- Isolated working directories for concurrent agents.
- Visible connection, synchronization and worker health.
- A safe way to update KBL while it manages its own development.

Keep the running instance independent of the checkout agents modify. Build and validate a new version,
upgrade the running instance and support rollback without losing the work queue.

### Separate the disposable demo from daily use

Both [dev/up.sh](../../dev/up.sh) and [dev/down.sh](../../dev/down.sh) call Compose with
`down --volumes`. The [Compose file](../../dev/compose.yml) mounts `felix-data` at `/var/lib/felix`
and separately binds `./state` for bootstrap and runtime files. Keeping just the broker volume is
not a recovery plan. Verify that the control plane, team identity, broker and tracker can reconnect
to the same history without reseeding it.

Keep the disposable quickstart for CI and demos. Give the daily installation its own Compose project,
volume names and state directory outside agent worktrees. Its operations should have distinct semantics:

| Operation | Required behavior |
|---|---|
| Initialize | Create the installation once. Refuse to seed over existing data or a partial installation. |
| Start or stop | Reattach existing state, check health and report the active team and last replayed position. Never remove volumes. |
| Back up and restore | Capture a consistent recovery point and required configuration. Restore into an isolated instance before trusting the backup. |
| Upgrade | Pause new claims, drain or explicitly hand off active work, record the running build and log format, back up, then switch to a pinned build. |
| Roll back | Check reader compatibility first. If the old binary can't read the new log, stop and plan recovery; never discard post-upgrade work by silently restoring an old snapshot. |
| Reset | Keep destructive reset separate from stop, scoped to a named installation and explicitly confirmed. |

For the restart drill, create one unanswered question, one held item, one pending proposal and one
open PR. Record their IDs and holder, restart the stack, then compare the replayed state. A held item
must either recover with one valid holder or become available once after expiry. Re-running ingest
must not duplicate the roots. Answer the original question and complete it with a replacement worker.
Run this before trusting the installation with the milestone backlog.

## 7. Sequence the work

Temporarily deprioritize additional integrations, advanced analytics, scale work and nonessential
visualizations. Start using KBL for its own development as soon as the first workflow is reliable.

| Phase | Deliverable | Rough effort |
|---|---|---:|
| 0 | Exercise current workflows, document friction and establish a persistent environment | 2-3 days |
| 1 | Project workspaces, scoped navigation and scoped agent execution | 5-8 days |
| 2 | Core agent skills, repository instructions and completion requirements | 4-6 days |
| 3 | Decision inbox, question lifecycle and operational diagnostics | 4-6 days |
| 4 | Coherent dashboard UX and simplified project onboarding | 5-8 days |
| 5 | Validate and repair the spec-to-delivery workflow | 5-10 days |
| 6 | Sustained dogfooding, recovery testing and refinement | 5-10 days |

Budget roughly **6-10 engineer-weeks**. These are preliminary estimates, not a completed implementation
audit or a calendar commitment. Some work can proceed in parallel, with more of it managed through KBL
as the milestone progresses.

### What to build and verify first

Use small changes with an observable outcome. Persistence and dashboard scoping can start in parallel.
Don't hand the backlog to unattended workers until the claim, escalation and restart cases pass.

| Change | Starting points | Evidence required to move on |
|---|---|---|
| Establish a baseline | [Quickstart](../../README.md#quick-start), [source form](../../dashboard/src/ui/sources-view.ts) | Record time, manual steps and first failure from import to claim. Repeat with a durable restart. |
| Scope dashboard reads and actions | [State](../../dashboard/src/state.ts), [views](../../dashboard/src/views.ts), [shell](../../dashboard/src/ui/shell.ts), [Home](../../dashboard/src/home.ts) | In a two-repo fixture, clear filters, reload, navigate back and switch during a bulk selection. No stale count or action crosses projects. |
| Bind supervisor and claims | [Supervisor tests](../../mcp/src/supervise/tests.rs), [MCP work tests](../../mcp/src/work/tests.rs), [claim checks](../../dev/check-tracker-claims.mjs) | Give Felix the highest priority item. Drain KBL, restart a worker with a hold and stop the KBL pool. Felix remains independent throughout. |
| Deliver the first skills | [Work client](../../mcp/src/work.rs), [supervisor check](../../dev/check-supervise.mjs) | A fresh worker follows repository rules without a custom prompt, reports progress and parks an ambiguous task through KBL. |
| Close the decision loop | [Inbox](../../dashboard/src/inbox.ts), [actions](../../dashboard/src/ui/inbox-actions.ts), [work checks](../../dev/check-tracker-work.mjs) | Kill the asking worker, answer in one of two tabs and verify one accepted answer reaches the replacement worker. |
| Deliver from a spec | [Editor UI](../../dashboard/src/ui/doc-editor-view.ts), [spec editor check](../../dev/check-spec-editor.mjs) | Complete the walkthrough in section 5, including a conflicting save and a changed requirement. |

These are proposed extensions to existing checks, not claims that those checks already prove the
milestone. Re-estimate after the first restart and two-pool trials. Durable bootstrap and the
dashboard-to-supervisor command path are the largest uncertainties in the initial estimate.

## 8. Bootstrap KBL using KBL

### Stage A: Bootstrap manually

Use existing development tools to establish a durable local installation, KBL project selection,
project-pinned agents, core worker, implementation and escalation skills, and a reliable way to see
and answer questions.

### Stage B: KBL develops KBL

Put the remaining usability backlog into KBL. Start with one or two agents working against `GetFelix/KBL`
and supervise them through the dashboard. Record each intervention outside KBL caused by a product
limitation as a usability defect.

### Stage C: Add a second repository

Introduce Felix or another active repository and run independent agent pools. Look for assumptions
that single-project use hides, particularly around project scope, repository conventions, worker
configuration and conflicting priorities.

### Stage D: Develop features through KBL

Use the spec and design editor to define a real KBL feature. Have agents refine it, decompose it,
implement it and deliver it. Use this as the end-to-end acceptance test.

## 9. Define what "really usable" means

| Acceptance criterion | Proposed target |
|---|---|
| Add a repository and start its first agent | Under 5 minutes after installation |
| Agent claims work from the wrong project | Zero |
| Human questions lost or left invisible | Zero |
| Work lost during normal restarts or upgrades | Zero |
| Identify why an agent is idle | Under 30 seconds |
| Answer a routine agent question | Directly from the inbox |
| Understand project status | Under 1 minute |
| Routine work requiring manual agent prompting | Under 10% |
| KBL development managed through KBL | At least 80% |
| Concurrent operation across repositories | At least two independent projects |

### Measure the pilot

Use the first two weeks of daily use as a reporting window. Publish raw counts alongside percentages
and keep the two repositories separate. If too few items exercise a path, call it untested rather
than treating zero observations as success.

- **Onboarding:** Start the clock when an operator chooses Add project on an installed system. Stop
  at the first confirmed claim, not when the supervisor accepts the request. Use a repository with
  at least one known eligible issue.
- **Manual prompting:** Count distinct routine roots that needed an out-of-band instruction to start,
  redirect or resume an agent, divided by routine roots attempted. An answer through the KBL inbox
  or a normal PR review isn't an intervention. Record the reason whenever an operator leaves KBL.
- **KBL adoption:** Compare merged KBL development PRs linked to a KBL-managed attempt with all merged
  KBL development PRs in the window. Agree on exclusions such as automated dependency updates before
  the pilot. Don't use the KBL queue alone as the denominator; it can't show bypassed work.
- **Isolation and decisions:** Compare each claim's effective target with its worker binding, including
  resumed claims. Reconcile open questions in the log with visible inbox entries and recorded answers
  with the next attempt's context. Report unresolved age separately from missing questions.
- **Operator comprehension:** Ask someone who didn't start the pool to identify the active project,
  what's blocked, why a worker is idle and the next action. Time the exercise without explaining the
  UI. Record the first misleading label or missing link.

The ultimate test is whether an engineer naturally opens KBL to start work rather than opening a
terminal and prompting an agent directly.

## 10. Implementation steps

Filed in build order as [#631](https://github.com/GetFelix/KBL/issues/631) to
[#644](https://github.com/GetFelix/KBL/issues/644), steps 1 to 14, in the milestone **KBL builds KBL**. Build order, each step ships by itself and says what it proves. S is under 300 changed
lines, M up to 800, L more. A step that adds a route, MCP tool or record kind updates
[threat-model.md](../threat-model.md); one that adds a record field bumps the log format and adds a row
to [upgrades.md](../upgrades.md). Steps 1, 3 and 5 can run in parallel. Stage A (section 8) is steps 1
to 8; the backlog goes to unattended workers only after steps 5 and 8 pass.

1. **A durable local installation.** A second Compose project beside the disposable quick start, with
   its own volume names and a state directory outside the checkout (default `~/.local/share/kbl/<name>`).
   The control plane runs on its one-node Raft store (`FELIX_RAFT_NODE_ID`, `FELIX_RAFT_DATA_DIR`,
   `FELIX_RAFT_PEERS`) instead of memory, and the seed, finalize and IdP steps either run once or are
   idempotent. `init` refuses existing or partial data; `start` and `stop` never remove volumes and
   `start` reports the team and the replayed position; `reset` is separate, named and confirmed.
   Opens with a spike on what the dev stack loses on restart today (control plane, IdP keys, minted
   tokens, the seeded tenant). Depends on: none. L. Proves: the restart drill in section 6 passes in a
   new `dev/check-restart.mjs`, and the quick start is unchanged.
2. **Baseline.** Run the first workflow on the durable installation by hand: add KBL, import, admit,
   start a pool, answer a question, review a PR. Record the time, every manual step and the first
   failure in [usability-test.md](../usability-test.md), and file each failure. Depends on: 1. S.
   Proves: the later steps are measured against a recorded starting point.
3. **Project identity in the core.** The project key (team, provider, canonical repository) derived
   from an item's effective target with `work_context`'s ancestry rules, in `kbl-core` and exposed
   through wasm, so the tracker and the dashboard agree. Items with no or an ambiguous target are
   **Unassigned**. Cross-project prerequisites are marked as external. Depends on: none. M. Proves:
   a child with no repo of its own lands in its root's project, two rules on one repository give one
   project, and the dashboard and the tracker count the same items per project.
4. **Project scope in the dashboard.** A `project` scope in `ViewState` and `AddressState`, separate
   from the repo facet; the Projects sidebar group, the all-projects view and **Project unavailable**;
   scope applied before counts, facets, grouping, search and bulk targets; Home, saved views, refresh,
   history and copied links keep it; a switch clears marked rows and open actions, drops stale
   responses and keeps unsaved editor text under its document key. Depends on: 3. L. Proves: in a
   two-repo fixture no count, row or action crosses projects through any of those paths.
5. **Workers bound to a project.** A supervisor's `project` in its config, carried on the worker's
   start record. The tracker checks the binding in `work_peek`, `try_assigned`, `try_claim` and the
   resumed and recovered paths of `claim_loop`; an omitted filter on a bound worker means its project,
   never every project; a hold in another project refuses the switch and names the item; completion
   checks the submitted PR's repository. The supervisor uses a state directory per project and never
   retries without the filter after `needs_format_15`. Depends on: 3. L. Proves: the claims check
   with Felix's highest-priority item, a drained KBL queue, a restarted worker with a hold and a
   stopped KBL pool: Felix stays independent throughout and no KBL worker claims Felix work.
6. **Skills at the point of work.** `kbl-worker` and `kbl-escalate` with every supervised launch, and
   the procedure for the claimed kind (`triage`, `augment`, `fix`, `fix_check` and `update_branch`)
   attached by the MCP client to each claim, fresh or resumed. The procedure's name and revision are
   recorded on the attempt. A pool is limited to the kinds it has procedures for; excluded work shows
   why; a procedure that fails to load pauses replacement launches without spending tries. Depends
   on: 5. L. Proves: a fresh worker with no custom prompt follows the repository's rules, reports
   progress and parks an ambiguous task through `work_ask`.
7. **Completion requirements.** A `fix` completes only with a linked PR in its project's repository or
   a reviewed reason no change was needed; triage and augment need neither. **PR open** shows apart from
   **Merged**, and a failed check stays visible with its follow-up. Depends on: 6. M. Proves: a
   completion without the evidence is refused with a reason, and the refusal is on the log.
8. **The decision inbox.** Project and global **Needs you** with owner, context, recommendation, age
   and the items each question blocks; inline answers ([#520](https://github.com/GetFelix/KBL/issues/520));
   no default chosen by an empty form; the typed answer kept on a failed write; a duplicate answer shows
   the recorded one; **Answered, waiting for worker**, then the new holder; overdue with no owner;
   `waits_on_outside` shown apart from questions. Depends on: 4. L. Proves: kill the asking worker,
   answer in one of two tabs, and exactly one answer reaches the replacement worker's `work_context`.
9. **Why nothing is moving.** The overview's chain from source to worker (section 4), each count
   opening its items, diagnosed in order. The tracker explains eligibility (the first unmet
   constraint for a worker against the ready set) so the dashboard runs no second scheduler. Last
   sync per source ([#553](https://github.com/GetFelix/KBL/issues/553)). Depends on: 4, 5. L. Proves:
   for each row of the table in section 4 a fixture produces that explanation and no other.
10. **Start agents from the dashboard.** A project-scoped start request the tracker records with a
    request ID, target supervisor and count; the registered local supervisor acknowledges it and
    applies `supervise_start` with the project's filter; **Requested**, **Acknowledged**, then live and
    busy counts, **Waiting for work** and **Supervisor offline**. No shell command leaves the browser,
    and a replayed request starts nothing. Depends on: 5, 9. L. Proves: two projects' pools start,
    stop and replay independently from the dashboard.
11. **Add project and admission.** The Add project flow with a preview of matching issues, **Review
    imports myself** or **Let agents triage**, skipping triage as an explicit advanced choice, empty
    versus failed sync, and **Queue triage for existing issues** with ingest's deterministic child IDs,
    rechecked on write ([#596](https://github.com/GetFelix/KBL/issues/596)). Depends on: 4. L. Proves:
    the #596 case shows "93 waiting for your review; 0 ready", and a retried backfill creates nothing
    twice and undoes no later decision.
12. **Upgrade, backup and rollback for the installation.** Pause claims, drain or hand off, record the
    build and log format, back up with `kbl-tool work export`, switch to a pinned build; rollback
    checks the old reader's format first and refuses rather than discarding work. Depends on: 1. M.
    Proves: an upgrade and a refused rollback on the restart drill's log lose no item.
13. **Spec to delivery.** The walkthrough in section 5 on the project-scoped pools feature, with
    drafts that survive closing the tab, the four save labels, the stale save and the changed
    requirement. Fixes go in as they are found. Depends on: 4, 8. L. Proves: the walkthrough's five
    steps complete with each missing link recorded or fixed.
14. **Close-out and pilot.** Metrics for section 9's criteria per project, raw counts beside
    percentages, the operator comprehension exercise, and the start of Stage B. Depends on: 1 to 13.
    M. Proves: each criterion has a number or is marked untested.

Step 14 built `kbl-tool work pilot`, which reports each criterion in section 9 from the log and a person's observations,
raw counts beside percentages, and marks the rest untested; [pilot.md](../pilot.md) has the observations, the
comprehension exercise and the checklist for starting Stage B.

### What step 1 built

- `dev/local.sh` (`init`, `start`, `stop`, `status`, `reset`) and `dev/local.yml`, laid over `dev/compose.yml`. The
  quick start's files are unchanged. An installation's compose files and scripts are copied to
  `~/.local/share/kbl/<name>/stack`, so a change to the checkout reaches it only through a new installation (or
  step 12's upgrade).
- What the spike found the dev stack loses on restart: the control plane (in memory), the volumes and `dev/state`
  (`up.sh` and `down.sh` delete both), the tracker's sign-in key (made inside the container at start) and the IdP's
  key (made at each start). The first three are kept now. The IdP's key does not need to be: Felix reads its JWKS
  again and tokens it already issued stay valid. The seed and the feature finalize were already safe to repeat, and
  `start` runs both again.
- The images are pinned at `init`: the published release (`--tag`, default this checkout's version) or a build of this
  checkout tagged with its commit (`--build`).
- `dev/check-restart.mjs` covers the question, the held item and the proposal. The open PR and re-running ingest are
  not in it yet: both need GitHub, which the drill does not stub. It runs against an installation by hand, not in CI,
  and needs an installation of its own, because it must release nothing (a release spends a try) and so refuses a log
  with other ready work.
- An installation shares the quick start's host ports, so the two cannot run at once. `init` and `start` refuse when
  one of those ports is taken.
