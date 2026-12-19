# Feature spaces

Design for issue [#514](https://github.com/GetFelix/KBL/issues/514). Status: the records, their fold and the light are built in
`kbl-core` (log format 30, step 1 below), and so are the person routes (step 2), the decider grant (step 3), the claim
contract (step 4), stale work (step 5), publishing a spec with its split and the spec update a ruling opens, agent proposals (step 7)
and ingest's spec copy and upstream proposals (step 8). Everything after them is not.

A feature is bigger than one issue. Its spec is in a pull request, the argument about it is scattered over issue
comments, a chat and a call, and nobody can say which of the answers stuck. Agents then build against whichever
answer they read last. This page designs a **feature space**: one place per feature that holds the spec, a
discussion thread, the decisions that were committed, and a light that turns green when the recorded work says the
feature is ready.

The tracker still runs no model. It stores records and folds them. Splitting a feature, drafting a spec change,
triage and redoing stale work are claimable items that external agents take. The page shows recorded fields only,
and the green light is a fold over recorded state, never a verdict someone generated.

The three decisions in the issue are settled and this page works inside them:

1. The spec lives in the repo, as a design doc reviewed in pull requests. KBL links it and versions it by commit.
   Updating the spec after a decision is claimable work: an agent drafts the pull request, a person merges it.
2. The feature owner and a `decider` role commit decisions and are the only ones who supersede one. Agents never
   commit. They propose, and a person accepts. Every decision records who committed it.
3. Only the button in KBL commits. An upstream signal shows up as a proposed decision that a decider confirms in KBL.
   KBL writes "Decision committed by X" back upstream. The committed text is a frozen copy. A `/decide` command from a mapped decider
   does the same.

**Terms**

- **Feature:** a root item of kind `feature`. It owns a spec link, a thread and a set of decisions, and the work under it.
- **Ruling:** one committed decision. The record kind and the API say `ruling`, and the dashboard says "Decision".
  The word is different on purpose: the tracker already has a `decision` record and a `decide` tool, which are an
  agent's own reasoning inside one attempt ([decision-replay.md](../decision-replay.md#what-gets-recorded)). A ruling
  is a person's commitment about a whole feature. The two never share a record, a route or a tool name.
- **Ruling set:** the rulings not yet superseded. Its **version** is the offset of the last record that changed it.
- **Proposal:** a ruling someone suggested and a decider has not yet accepted or rejected.
- **Spec commit:** a git commit of the spec file that a person published to the feature.

## What a feature is

A feature is a root. Its descendants are ordinary items: `split` items, the fix roots under them, reviews, questions.
Because it is a root, it already has what a tree needs: a budget, the depth cap, "the parent cannot complete while a
child is open", and the dashboard's tree view. Nothing is invented for grouping.

A feature differs from other roots in four ways:

- A person creates it. Ingest never does, and an agent cannot post one. (A GitHub issue can seed one: the creating
  person names the issue, and it becomes the feature's upstream link.)
- It is never claimed. It has no fix, so `work_next` skips it. Only the items under it are claimed.
- It has a spec link, a thread and rulings, which are the records below.
- Its stage is shown as a light (see [The green light](#the-green-light)) as well as the usual board stage.

It belongs to one team and one repo for its spec. Work under it in other repos goes through the existing
[prerequisite](../work-tracker.md#prerequisites-in-another-repo) path.

## Records

All records go on the team's `work.events` with the feature's item id, and need a new log format. A tracker
that does not know the format refuses to start on the log, as for every other format
([upgrades.md](../upgrades.md#formats)). Old logs are unchanged: a team with no feature has none of these records.

| Record | Fields | Written by |
|---|---|---|
| `feature_created` | `title`, `owner` (a person), `source`, `repo`, `items`, `max_depth`, optional `upstream` (an issue id) | A person: triager or above |
| `feature_owner_set` | `owner` | Admin |
| `spec_linked` | `repo`, `path`, at most 256 bytes each. Linking another file clears the published commits | Owner or decider |
| `spec_published` | `commit` (40 lowercase hex), `covers` (ruling numbers, at most 40), `resplit` (a flag, default false). The publisher is the record's `by`. The `digest` of the file comes later, in ingest's `spec_fetched` | Owner or decider |
| `thread_entry` | `n`, `entry_kind` (`comment` or `question` from a person, `finding` from an agent), `text` (at most 4 KiB), `reply_to`. The author is the record's `by` | A reviewer or above. An agent holding an item under the feature may write `finding` entries, at most 5 an attempt |
| `thread_resolved` | `entry` | Owner or decider |
| `plan_approved` | `split` (a gated `split` item of the feature). Format 44 ([Approving the plan](#approving-the-plan)) | Owner or decider |
| `ruling_committed` | `n`, `title` (at most 120 bytes), `text` (at most 2 KiB), `supersedes` (a ruling number or none), `from_proposal` (a proposal or none), `expected_version`; `affects` (items, at most 100) comes with step 5. The committer is the record's `by`, and the fold keeps the newest published commit at that point as the ruling's `spec_commit` | A person who is the owner or a decider |
| `ruling_proposed` | `p`, `title`, `text`, and `source` (see below) for an agent's or an upstream proposal. The proposer is the record's `by`; a person's proposal has no `source` | An agent holding an item under the feature, a person, or ingest |
| `spec_fetched` | `commit`, `digest` (an artifact id of the file's bytes) | Ingest only |
| `proposal_source_changed` | `p`, `change`: `edited` with the new body's `digest`, or `removed` | Ingest only |
| `writeback_posted`, `writeback_failed` | `ruling`, and `url` of the comment (at most 512 bytes) or `why` (at most 1 KiB). The queue entry itself is made by the fold when the ruling is committed | Ingest only |
| `writeback_retried` | `ruling`. Only a failed write-back, at most 5 times | Owner or admin |
| `proposal_accepted` | `p`, `ruling` (the number the commit took) | Owner or decider |
| `proposal_rejected` | `p`, `reason` (at most 1 KiB) | Owner or decider |
| `feature_closed`, `feature_reopened` | `reason` | Owner or admin |
| `rulings_seen` | `item`, `version` | An agent holding the item |

A proposal's `source` is one of two shapes (a `finding` thread entry carries the agent shape too): `{kind: "agent", agent, item, attempt}` for an agent, or
`{kind: "upstream", source, repo, issue, comment, author, url, digest}` for an upstream signal. The tracker takes
`proposer` from the token and `agent` and `item` from the claim, so neither is a body field.

A ruling is frozen. `text` is written once, with known secret shapes replaced by `[redacted]` the same way a note is,
and no record edits it. A ruling is changed only by superseding it. `supersedes` points at another ruling, and the
fold marks that one superseded by this one. A ruling cannot be removed. To retract one, supersede it with a ruling
whose text says so. The old text stays on the log and on the page, struck through.

A proposal from upstream carries a copy of the comment body in `text` and a `digest` of the body as it was read.
Nothing later reads the comment again to build a ruling.

## Routes

All person routes take the usual `request_key`. Under teams they sit at `/v1/teams/{team}/work/...` like the others.
Each route runs the permission check before the append, so a refused call writes nothing.

| Route | Record | Who |
|---|---|---|
| `POST /v1/work/features` `{title, repo, owner?, upstream?, items?, max_depth?}` | `feature_created` | Triager or above. `owner` defaults to the caller. The budget defaults and ceiling are in [Budget and depth](#budget-and-depth) |
| `POST /v1/work/features/owner` `{feature, owner}` | `feature_owner_set` | Admin |
| `POST /v1/work/features/spec/link` `{feature, repo, path}` | `spec_linked` | Owner, decider |
| `POST /v1/work/features/spec/publish` `{feature, commit, covers?}` | `spec_published` | Owner, decider |
| `POST /v1/work/features/plan/approve` `{feature, split}` | `plan_approved` | Owner, decider |
| `POST /v1/work/features/thread` `{feature, kind, text, reply_to?}` | `thread_entry` | Reviewer or above |
| `POST /v1/work/features/thread/resolve` `{feature, entry}` | `thread_resolved` | Owner, decider |
| `POST /v1/work/features/rulings/commit` `{feature, title, text, expected_version, affects?, from_proposal?}` | `ruling_committed` | Owner, decider |
| `POST /v1/work/features/rulings/supersede` `{feature, supersedes, title, text, expected_version, affects?}` | `ruling_committed` with `supersedes` | Owner, decider |
| `POST /v1/work/features/rulings/propose` `{feature, title, text}` | `ruling_proposed` | Reviewer or above |
| `POST /v1/work/features/proposals/accept` `{feature, proposal, expected_version, text?}` | `proposal_accepted`, then `ruling_committed` | Owner, decider |
| `POST /v1/work/features/proposals/reject` `{feature, proposal, reason}` | `proposal_rejected` | Owner, decider |
| `POST /v1/work/features/close`, `.../reopen` `{feature, reason}` | `feature_closed`, `feature_reopened` | Owner, admin |
| `POST /v1/work/features/rulings/writeback/retry` `{feature, ruling}` | `writeback_retried` | Owner, admin |
| `POST /v1/work/features/get` `{feature}` | None. Reads the page's data: spec, thread, ruling set, proposals, light | Viewer or above |
| `POST /v1/ingest/records` | `ruling_proposed` with an upstream source, `spec_fetched`, `proposal_source_changed`, `writeback_posted`, `writeback_failed` | Ingest token. It may write these five kinds and no other feature record. `GET /v1/ingest/features` and `POST /v1/ingest/specs` are its reads and its copy store |

Accept is one conditional append of two records, `proposal_accepted` then `ruling_committed`, folded together before
either is written. Felix may keep only the first after an answer is lost on a `Quorum` stream. The tracker then writes
the ruling before its own next write, once it sees that `proposal_accepted` at the offset the accept expected. A tracker
that stops, or loses the lease, before then leaves an accept with no ruling, and the decider finishes it with a commit
naming `from_proposal`. The accept reserves the next ruling number, and the fold refuses any other ruling
or accept until that proposal's ruling lands. `text` on accept lets the decider commit an edited version. The proposal keeps its original
text, and the ruling records `from_proposal`, so the page shows both.

The agent tools in `kbl-mcp`:

| Tool | Does |
|---|---|
| `work_rulings` | Reads the ruling set and its version for the feature above the held item, plus the published spec commit and path. Read only. With `ack: true` it also writes `rulings_seen` |
| `work_propose_ruling` | `{title, text}`. Proposes a ruling on the held item's feature. Writes `ruling_proposed` as the agent. At most 3 open proposals per agent per feature, 30 open from all agents, and 20 in all per agent, so a decider's queue stays short and one agent cannot use up the room |
| `work_feature_finding` | `{text}`. Leaves a `finding` on the held item's feature thread, at most 5 an attempt, 20 per agent and 100 unresolved on a feature. It never holds the light |
| `work_context` | Already exists. `finding` thread entries come back in it |

There is no agent tool to commit, supersede, accept or publish, and no way to ask for one: the fold takes these kinds
from a person's token only. Person MCP tools get `feature_status`, which reads what `features/get` reads, and
`feature_propose_ruling`. The deciding tools are not exposed over MCP at all. The button and the REST route are the
only paths, which is the third decision.

Decided in the build for person tools: `feature_status` posts to `features/get` and cuts the answer to at most 40
current rulings, 20 open proposals, 20 unresolved thread entries and 5 published commits, and says in `omitted` what it
left out. It returns only fields the page records and ranks nothing. `feature_propose_ruling` takes `feature`, `title`
and `text` and posts to the propose route, so it writes `ruling_proposed` as the token's person with no `source`, under
the same reviewer check as the page's button. A person's proposals are bounded like an agent's: at most 5 open and 20 in
all per person on a feature, and 30 open from all people, counted apart from the agents' and upstream's room. A decider
rejects one to free the slot.

## Who may do what

The existing roles are `viewer`, `reviewer`, `triager`, `admin` and `org_admin`
([Roles inside a team](../design.md#roles-inside-a-team)). A member has one of them. A feature adds one thing:

- **`decider`** is a second grant, held beside the member's role. Granting it writes `role_granted` on `org.events` with
  role `decider`, like any role, and records who granted it. An admin can grant it. It can be narrowed to some repos,
  as #120's roles can. A decider can commit, supersede, accept and reject proposals, and publish spec commits for the
  features in those repos. It adds nothing else: a decider who is a viewer still cannot answer a question.
- **The feature owner** is one person named on the feature. The owner has the decider powers on that one feature
  whether or not they hold `decider`. Admins and org admins hold decider powers too, so a team always has someone who
  can commit.

It is a separate grant, scoped to repos, and not a rung on the ladder. A ladder rung between `triager` and `admin` was
rejected because it would give every decider triage powers. The grant departs from "a member has one role in a team" in
design.md, and that is the intended change.

Agents hold no role here. They propose, and the token's kind decides: an agent token is refused on every committing
route with `403`.

## The claim contract

All seven points are built. Points 1 to 3 are `feature` and `rulings_version` on the claim reply, `rulings_version` on
`claimed`, `rulings_moved` on the `work_extend` reply and, until the holder acks, on the answer to `work_progress`,
`work_context` and every other write about the item, and `work_rulings` with `ack`. These carry versions only: a ruling's
text reaches the holder through `work_rulings`, and a proposal no decider has accepted moves nothing. Points 4 to 7 are `affects`, the
stale fold and the `rework` item.

Decided in the build for agent proposals: an agent's `ruling_proposed` and `finding` carry a `source` of the agent from
the token, the held item and the attempt, and the fold checks the hold, so a proposal cannot name work its writer does
not hold. Ids need no derived number: the proposal number comes from the fold's count. Beyond the 3 open per agent, agents
together have at most 30 open, and one agent makes at most 20 proposals and 20 findings in all on a feature; a feature
keeps at most 500 proposals, which takes 25 agents at their share. Findings are at most 5 an attempt and 100
unresolved on a feature, so resolving one frees room. A finding answers no entry. These keep a decider's queue short
and one agent from locking the rest out. A claim that ends, an item that closes or an agent that goes away leaves its proposal open,
and a decider rejects it to free the slot. `work_feature_finding` is the tool for a finding, and `work_context` returns
the feature's findings with the item's context.

Decided in the build: `affects` is also on accept, since the ruling an accept writes could not flag work otherwise. A
list that names a bad item, or that the budget cannot pay a rework each for, refuses the whole record (`bad_affects`,
`over_budget`), so a ruling is never committed with half its list. A stale item is one whose `rework` is not done;
the rework counts as done when it merged or completed, or a person closed it as done or dropped. A rework closed any
other way leaves the item stale, and a later `affects` or marking may name it again. Only a claimed item that is open or
done can be named. The fold creates the `rework` item itself, with an id derived from the item and the record's offset,
as it does for a `fix_check`, so a replay makes the same one. The ceiling of 200 items and depth 6 is a constant of the
tracker's build, not a setting an org admin changes; a setting is a later change.

1. **A claim carries the set.** Every claim of an item under a feature carries `feature: {id, spec: {repo, path,
   commit}, version, rulings: [{n, title, text}]}`, next to the standing rules. The text travels inline, as rules do:
   a short summary would let an agent misread what was decided. The set is capped so this stays small: at most 40
   current rulings of 2 KiB each, so a claim adds at most about 80 KiB. A commit that would pass 40 is refused with
   `too_many_rulings`, and the decider supersedes one first.
2. **The claim records the version.** The `claimed` record gets `rulings_version`, the version in the reply. This is
   what the item was built on.
3. **A moved set is visible while working.** `work_extend` answers with the current `rulings_version`. If it differs
   from the claim's, the reply says so, and the agent may call `work_rulings` to read the new set. With `ack: true` it
   writes `rulings_seen`, and the item's built-on version moves up to that one. An agent that does not look keeps the
   old version, and its item can be flagged.
4. **A decider chooses what a change invalidates.** Built work is not stale just because the set moved. Every commit
   and supersede carries `affects`, a list of items (at most 100) that the decider says the change invalidates. The
   commit panel lists the claimed items whose built-on version is older than the current set, none ticked, with
   their titles and stages. "Wording only, no rework" is the default: an empty `affects`. The fold accepts an item only
   if it is under the feature, has been claimed, and is not already stale. This keeps a wording fix or an unrelated
   ruling from touching 20 built items.
5. **Stale is a fold.** An item is **stale** when it is named in the `affects` of some ruling record, or marked by
   hand (`POST /v1/work/features/stale` `{feature, items, why}`, owner or decider, which writes `item_marked_stale`),
   and its rework is not yet done. The built-on version decides only what the panel offers. It never makes an item stale
   by itself.
6. **The redo is claimable.** When an item turns stale, the fold appends one `rework` item for it (a new kind, created
   by the tracker only). Its context carries the ruling that affected it, the ruling it replaced if any, and the item's
   own `so_far`. Any eligible agent may claim it. It is not the existing
   [redo from here](../decision-replay.md#redo-from-here), which is a person branching one attempt. When the rework
   item is done, the original stops being stale. A rework item sits beside the stale item, as a child of the same
   parent, so it takes no extra depth (see [Budget and depth](#budget-and-depth)).
7. **A held claim is not taken away.** A change does not cancel an agent mid-attempt. The attempt finishes, and if the
   item was named in `affects` it shows stale at once.

### Budget and depth

A feature is a root, so it has the root's work budget, but the defaults in
[Where work comes from](../work-tracker.md#where-work-comes-from-and-its-bounds) (12 items in the tree, depth 3) fit
one bug, not a feature. The person who creates the feature sets `items` and `max_depth` in `features` (the route
takes them), with a default of 60 items and depth 4, and a ceiling of 200 items and depth 6 that only an org admin
changes in the tracker's settings. Only the owner or an admin raises either later, with `feature_budget_raised` (the generic `budget_set` is refused for a feature),
within the ceiling. Like every budget, it only goes up through that record.

Depth, counting the feature as 0: a `split` item is 1 and the fix items it posts are 2. A fix that splits again is 3.
At depth 4 the shape feature, split, fix, sub-fix, review still fits, since a review is a child of the item it reviews
and does not draw depth beyond the item's own plus one. Three tree rules keep this from running into the cap:

- `spec_update` hangs directly under the feature, at depth 1.
- `rework` is a child of the stale item's parent, so it sits at the stale item's depth and never deeper than the cap.
- A feature's first `split` is at depth 1, so agents get the full depth below it.

The tracker's own items (`split`, `spec_update`, `rework`) draw from the budget like an agent's children. A feature
that spends its budget goes to Needs you with the light red ("budget spent"), and the owner raises it, splits by hand
or closes it, as for any root.

## Publishing a spec and splitting

A person publishes a spec commit with `spec/publish`. It is the "this spec is ready to build" act, and it is a
person-only record: an agent can neither publish nor move the published commit.

- Publishing the first commit creates one claimable `split` item under the feature, with the spec's repo, path and
  commit in its context.
- The agent that claims it reads the spec at that commit and posts `split` children with `work_post`, exactly as for
  any split: they draw from the feature's budget, obey the depth cap, and a child with an unfinished dependency is
  Blocked ([Splitting and ordering](../work-tracker.md#splitting-and-ordering)). The agent cannot publish and cannot
  create a feature. A bad split is edited or closed like any other child.
- A later commit creates a new `split` item only when the person asks for one in the publish call (`resplit: true`).
  Otherwise a published spec edit changes the page and creates no work, so a typo fix does not make an agent re-read
  the whole spec.
- The fold opens these items, so replaying the log gives the same ones. A budget that cannot pay for the split does not
  hold the publish back: the commit is recorded, the feature goes red as over budget, the answer says `split_refused`,
  and the owner raises the budget and publishes with `resplit`. A feature keeps its newest 200 published commits. The
  oldest leaves and what it covered stays covered, so the cap cannot leave a ruling uncovered.
- The same commit sent again with no new cover and no `resplit` is refused as `no_change`.
- From format 44 the `split` a publish opens is gated: what its agent posts is a plan, and none of it runs until a
  person approves it ([Approving the plan](#approving-the-plan)).
- When ingest has a connection to the spec's repo, it fetches the file at the commit, up to 256 KiB, stores it in the
  artifact cache by content hash, and records the hash as `digest`. The page shows that copy, so it shows exactly the
  bytes of the commit even if the branch moves or the file is later deleted. A fetch that fails leaves `digest` empty and
  the page links the commit instead. The fetch is a read of a file, not a model call. The copy is stored in the team's
  cache through the tracker, which holds the only Felix connection, under the same content hash an artifact has, and a
  `spec_fetched` may name only a copy stored there. Only a repo the worker's rules name is read, and the path must be
  plain segments.

### Approving the plan

A split fans one spec out into many items, and each one costs an agent's time. From format 44 a person sees the whole
cut, its order and what is left of the budget before any of it starts.

- The `split` item a publish opens is marked gated. The items its agent posts under it are live, counted against the
  budget and linked in order as before, but they are Blocked while the split is open, so no agent and no person can
  claim one.
- When the agent has posted the plan it completes the split as usual. A gated split may complete while the items it
  posted are open, as long as none has been started; it does not close, and it waits in Needs you as `plan_waiting`,
  which turns the feature's light red.
- The page shows the plan as one card: the items in the order they were posted, what each runs after, and the budget
  left after them. The owner or a decider approves it with `plan/approve`, which writes `plan_approved`. The split closes
  as completed, and its items become Ready as their order allows.
- To reject the plan, close the split item. Closing cancels everything under it, as for any item, and the person
  publishes again with `resplit` to have it cut again.
- `plan_approved` is a person's record: an agent or ingest token gets 403, and the generic records route refuses it
  unless the caller is an org admin. The fold refuses it for an item that is not a gated split of the feature
  (`outside_feature`, `no_plan`), a split already closed (`closed`), and one whose agent has not finished (`not_ready`).
- A split opened before the raise is not gated and runs as before. A split an agent posts as a child is never gated:
  only the one a publish opens is.

## Updating the spec after a decision

Committing a ruling does not change the spec. The tracker creates one claimable `spec_update` item under the feature,
carrying the ruling's text, the spec's path and the commit the ruling was made against. An agent drafts a pull request
that edits the spec, links it with `work_progress`, and completes. A person reviews and merges it, as for any pull
request. KBL never merges.

The item is done when its agent completes. The tracker follows the pull request of a root, and a `spec_update` is a child
of the feature, so it does not wait for the merge. The person merges the request, then publishes the merge commit and sets
`covers` to the ruling numbers it brings in. A ruling committed before a spec is linked opens no item, and neither does one the budget cannot pay for: the ruling still
lands, and the person writes it into the spec and publishes with `covers`. A ruling is **covered** once some published commit
lists it. The light stays short of green while any current ruling is uncovered, so a decision made on Tuesday and
never written into the spec cannot go unnoticed.

## Upstream

- **Signal to proposal.** Ingest watches the feature's upstream issue, the one named at creation. A marker on a comment
  becomes a `ruling_proposed` with `source.kind = upstream`. The marker belongs to the source's adapter. GitHub comments
  have no labels, so the GitHub marker is the `rocket` reaction (a thumbs-up in passing must not propose anything),
  from an account with `admin` or `write` on the repo, which ingest asks the API for. The rocket must be newer than the
  comment's last edit, so an edit asks the writer to rocket again. A source that does label comments
  can use a label later, and one with no marker (Jira, Azure DevOps, GitLab) proposes nothing. Only the issue named at
  creation is read: a record to add more issues is not built.
- **What ingest may write.** An upstream proposal, `spec_fetched`, `proposal_source_changed`, `writeback_posted` and
  `writeback_failed`, as the tracker's actor. The fold takes the last four from that actor only and refuses an
  upstream source from anyone else, so
  neither ingest nor a crafted record through a person route commits, accepts, rejects, supersedes, publishes or
  closes anything, or passes itself off as a person's or an agent's proposal.
- **Identity and bounds.** A proposal is numbered by the tracker. Nothing upstream picks an id: the comment's id is
  only a dedupe key, so a re-sync, a restart that lost ingest's state or a second worker never proposes a comment
  twice, even one a decider rejected. The title is the comment's first line and the text the comment as written (cut
  with a note past 1.9 KiB), so the tracker words nothing. Everything from upstream is bounded before the fold: field
  lengths, a web link only, 10 open per feature and 20 in all per marking writer (apart from the agents'), and per poll
  5 a feature, 20 a repo and 100 in all. The features listing is cut to the worker's source and repos before it is
  limited and pages with a cursor, so no feature waits behind another worker's; comments already proposed are skipped
  before any request.
- **Frozen text.** The comment body is copied into the proposal at the moment ingest reads it, with its digest. If the
  comment is edited before a decider looks, ingest writes `proposal_source_changed` and the proposal shows "source
  comment changed since proposed" beside the text it was made with. An edit back to the original clears the flag, and
  a deleted comment shows "source removed". After a decision, edits change nothing and are not even sent.
- **Proposer and author are different people.** The proposal shows the comment's author and the account that added the
  marker. The ruling's `committer` is always the decider who clicked.
- **Write back.** The fold queues a write-back with the commit itself, for every ruling on a feature that has an
  upstream issue, so a commit cannot lack one and no separate record can be forged or lost. Ingest posts one comment on
  that issue: "Decision committed by X: D4", then the committed title and text, copied as they were committed inside
  a code fence, and the feature id. Control and direction characters are dropped and an `@`, a `#` before a digit and
  an HTML comment opener are broken with an invisible space as well, so the text cannot ping anyone, close or link an
  issue or inject markup. The last line is a hidden mark naming the feature and ruling, which is the idempotency tag:
  before posting, ingest lists the issue's comments and looks for its own comment ending with the mark, so a lost
  answer, a crash before the record, a restart and a second worker find the comment and record it instead of posting
  again. `writeback_posted` takes the link once. The comment is written under ingest's own login, which ingest
  already skips when reading, so it does not come back as a proposal. It goes only to the issue named at creation,
  in the feature's own repo, through the source's own grant. This is a second write to GitHub beside the draft
  pull request ([Where work comes from](../work-tracker.md#where-work-comes-from-and-its-bounds)), so the credential
  needs issues: write on the repo.
- **When it fails.** A refusal (the issue is gone or locked, the credential may not comment, the source cannot
  comment) ends in `writeback_failed` with the reason at once, and any other error after 4 tries with 2, 4 and 8
  polls between them, counted in polls whether or not the feature is read in each. The ruling stands, the light never
  reads write-backs, and a failed one leaves the queue. The page shows it to the owner, who puts it back with
  `writeback_retried` once the cause is fixed, at most 5 times for a ruling. A poll posts at most 3 comments for a
  feature, 5 in a repo and 20 in all, counted when the post is tried, and a refused record ends the comments for
  that poll. A rate limit, including GitHub's secondary one (a 403 with `retry-after`, `x-ratelimit-remaining: 0` or a
  message naming a rate limit or abuse detection), waits and costs no try. Without its own login ingest cannot find an
  earlier comment, so it posts nothing and the ruling's write-back fails; for an App the login is read from GitHub.
- **A superseding ruling** is a ruling like any other: it gets its own comment, which says "D5 (supersedes D3)".
  Earlier comments are never edited or deleted. The link to the feature page is left out until the page exists,
  and the comment names the feature id.
- **`/decide`.** A comment `/decide <proposal> <digest>` on a feature's upstream issue commits that proposal when it
  comes from an account that maps to a person who may decide this feature now. Ingest only relays the comment's facts;
  the tracker decides, and the fold re-checks what it can read back from the log.
  - *Login mapping.* A mapping is keyed by GitHub's numeric account id (`user.id`), never by the login, which can be
    renamed and then taken by someone else. The login is kept only for display. A person asks for a code (`POST /v1/work/logins`), which is logged only as a SHA-256, and posts
    `/kbl-link <code>` from the upstream login on one of the feature's issues. The tracker verifies it and writes
    `login_mapped` with the comment as proof and the id of the comment's author. The person proof of the [Sources design](sources.md) is not built, so
    this stands in for it. An org admin may vouch for an account with no proof, and must name its numeric id (`gh api users/<login> --jq .id`); a
    login alone is refused. A mapping is revoked by `login_unmapped`,
    by the mapped person or an org admin. A person cannot map another's account, and an upstream user cannot create a mapping.
  - *Authority.* The mapped person must be the feature's owner, an admin or hold a `decider` grant covering the repo,
    read from the org log when the command arrives. Removing the person or the grant stops their next `/decide`
    with nothing to clean up. Without an org log a command is refused, because a token file holds no grant.
  - *The command.* It names the proposal number and the first 16 or more hex digits of the SHA-256 of the proposal's
    title and text, which the feature page shows. It is refused if the digest does not match, the proposal's source
    comment changed, the command was edited, is older than 7 days, or was not written after both the mapping and the
    proposal.
  - *Once.* The note a command leaves (`decide_handled`) holds the comment id, so a re-sync, a restart or a second
    worker finds it handled. A command on a decided proposal is a visible `already_decided`. A committed note is
    taken by the fold only when the ruling, the proposal and the mapping back it.
  - *Bounds.* 5 mappings per person, 500 per team, 3 pending codes per person, a code lives an hour. Only refused
    notes count, and for a day: 10 per account, 200 per feature and 20 for accounts nobody mapped. A command over a cap
    still gets a short `rate_limited` note (20 a day at most); a successful `/decide` never counts, and no lifetime
    total closes a feature, so the log grows by at most those notes a day. When even that room is full the command
    stays pending and runs when the window allows; after 72 hours it gets its `rate_limited` note from a second room of
    20 a day. Ingest drops a command from an unmapped account before counting it or writing a note. It remembers one
    thing per feature, the highest such comment it held and the poll whose mapping listing held it, and a later poll
    with a newer listing drops every unmapped comment up to it in one pass, so junk costs one extra visit per batch and
    no memory per comment. It relays 5 commands per feature and 20 per poll. A command a cap holds also holds later
    `/decide` comments on the same proposal, so rulings land in comment order; other proposals go on. A command older
    than 7 days is refused as `too_old`, checked before the caps so a held command does not outlive it. That note counts in
    the same daily caps as any refusal; over a cap the command is dropped with no note, and either way it is final.
    Progress is by comment id: the watermark (`commands_read`) is the id up to which every comment reached a final
    outcome (a ruling, a note, a mapping, or nothing to act on). Comment ids rise with creation, so editing old
    comments changes nothing and a flood only costs polls: each makes 12 requests past the watermark, or 70 when it is
    behind (about 30 new pages, 10 comments a second), inside a budget of 300 comment requests a poll charged per
    request and shared by the features in rotation. Command reading is opt-in (`decide_commands` in `ingest.json`, off
    by default): off, proposals still sync and no command is read. A page number is a position, so a comment deleted between two page fetches can slide into a page already
    read: ingest checks that the thread's last comment is still at its place after the first page and every 10 more, and
    when it is not it relays what it read, moves the watermark to the last page that passed a check, and starts the
    walk over once with a fresh baseline if none had. Anything not final
    (a transport error, a cap, `source_closed`, `needs_org_log`, a lost reply) holds it at that comment. A refusal
    records a fixed reason, the account and the person, never the comment's text.
  - *The ruling and its note.* The accept and the ruling are written first as one batch. The note follows as a write of
    its own, so a note the fold refuses (the mapping was removed after a lost reply) cannot undo or block the ruling.
  - *Write-back.* The ruling is committed through the accept path, so the write-back reuses the queue above.
  A `/decide` comment is never made into a proposal.

## The green light

The light is computed from the fold of `work.events` by one function, `feature_light(feature)`, in `kbl-core`. The
tracker, the dashboard (through the wasm build) and the metrics all call that one function, and nothing else
decides it. It reads records and counts. It never reads text.

**Green** means all of these hold:

1. The feature is open (no later `feature_closed`).
2. At least one spec commit is published.
3. No proposal is open, and no accepted proposal is waiting for its ruling to be written.
4. No thread entry of kind `question` is unresolved.
5. Every current ruling is covered by a published spec commit.
6. No item under the feature is stale (named in an `affects` or marked by hand, with its rework not done), and no `rework` item is open.
7. Every item under the feature is in the Done stage. Under the existing fold, a fix with a pull request is Done only
   when the request merged. Items dropped or closed count as done only if they were closed as dropped by a person. A
   cancelled item counts as the item it was cancelled with does, so work an agent's `done` made moot is done once that
   work is.
8. At least one item exists under the feature other than the `split`, `spec_update` and `rework` items.

**Not green** is one of three:

- **Gray:** no spec commit is published (condition 2 fails alone). Nothing can be built yet.
- **Red:** a person must act. Condition 3, 4, 5 or 6 fails, any item under the feature is in Needs you, or the feature's work budget is spent.
- **Amber:** everything that needs a person is clear and work is still open (conditions 7 or 8 fail). Agents have work.

A closed feature shows `closed` instead of a colour. The checks run in that order: gray, then red, then amber, so the page shows the most urgent reason first. The page
lists every condition with a tick or a cross and the count behind it ("2 open proposals", "1 stale item: gh-1204"),
so a light is never unexplained, and each number links to its records.

The light does not say the feature is good, only that everything the design asks for is recorded. It can go back from green: a new proposal, a ruling whose `affects` names built items, or a
reopened item turns it red or amber. A shipped feature is closed by a person so it stops moving.

## What it maps to in Felix

This needs nothing new in Felix. Following the [Felix mapping](../work-tracker.md#the-felix-mapping) for the rest of
the tracker:

| Part | Felix |
|---|---|
| Every record in the [Records](#records) table | `work.events`, the one place a feature's story is read from. The tracker is still the only writer |
| The ruling set, the open proposals, the light | A fold of `work.events`, held in the tracker's memory, rebuilt on start. Nothing else is stored |
| The page's data read model | A key in the items cache, `feature/<id>`, written with `cache_put_if` at the version read. It is a projection: delete it and the fold rebuilds it |
| The spec copy at a commit | An artifact in the artifacts cache, by content hash. Written once, never changed |
| Claims | The same ready streams and one consumer group. `split`, `spec_update` and `rework` items are ordinary ready items |
| The version in a claim | An offset on `work.events`, the same kind of number as a rules version |
| Committing under a race | The record's own `expected_version` against the fold, plus the tracker being the sole writer: see below |
| Write-back | Queued by the fold with the commit, settled by a record on `work.events` after a call by ingest. The comment's last line is a hidden mark with the feature and ruling number, its idempotency tag |

The tracker folds every feature's records together with everything else, so a ruling and the claim that carries it
are in one order: a claim after a commit always sees the commit, because the claim's reply is built from the fold the
commit has already entered.

## Failure cases

- **Two deciders race.** Both read version 812 and click commit. The tracker is the single writer, so one append lands
  first, as offset 813. The second carries `expected_version` 812, which the fold finds is no longer the current
  version, and refuses with `409` `rulings_moved`, writing nothing. The reply holds the current set so the dashboard
  can show what changed. The decider reads it and commits again. Without this, two people could commit rulings that
  contradict each other with neither having seen the other.
- **Two deciders supersede the same ruling.** The second names a ruling that is no longer current, and the fold
  refuses it with `409` `not_current`. No ruling is superseded twice.
- **A supersede chain.** D1 is superseded by D3, which is superseded by D7. Only D7 is in the set. The thread shows the
  whole chain, D1 and D3 struck through, each linking to the one that replaced it. A supersede can point only at a
  current ruling, so a chain is always a line, never a tree. A ruling that supersedes nothing starts a new line.
- **An `affects` that names the wrong item.** An item outside the feature, never claimed, or already stale is refused
  with `409` `bad_affects` and the commit writes nothing. A wrong but valid choice is fixed by marking the item stale by
  hand, or the rework item is closed by a person; nothing is rolled back.
- **The budget runs out mid-feature.** A create over the budget is refused and logged, the feature goes red with
  "budget spent", and the owner raises it within the ceiling.
- **A decision on a closed feature.** Commit, supersede, publish, propose, accept and thread writes on a closed feature
  are refused with `409` `feature_closed`. Reading still works. Reopening is a record, and everything refused while it
  was closed stays refused, because nothing was queued. Upstream proposals that ingest finds on a closed feature are
  dropped and not retried, so reopening does not release a pile of old signals.
- **Close races a commit.** The log orders them. A commit that lands after the close is refused, a commit that landed
  first stands and shows in the closed feature.
- **A proposal that arrives after the feature changed.** Accepting needs the current `expected_version`. A proposal
  made against an older set is still acceptable, but the decider sees the rulings that landed since.
- **Accepting an already-handled proposal.** A second accept or a reject after an accept is refused `409`
  `proposal_closed`, so it cannot mint a second ruling.
- **An agent loses its claim after proposing.** The proposal stays. It is a record by an agent that did hold the item
  when it wrote it, and a decider reads it as a suggestion.
- **Spec fetch fails.** The page links the commit and shows no copy. The light is unaffected, since it reads the
  commit, not the file.
- **A deleted upstream comment.** The proposal stays with its frozen text and shows "source removed" if ingest sees
  it gone. Deleting the source does not retract a ruling.
- **Team under load or a lost lease.** As for every other route: `503`, nothing written.

## The dashboard

Route: `?view=features` for the list and `?view=features&feature=<id>` for a page, listed in the sidebar under Features, one row per feature with its light. `G` then `F` and the palette open it too. The list and the page read the wasm fold, so they work signed out; the buttons use the signed-in person's token and call the person routes, and each stays in the page when it cannot act and says why. What the buttons may do comes from the `viewer` block of `features/get`, which only decides whether a button is on: the tracker checks again on every write, and its refusal text is shown as it came. The page follows
[Dashboard UX](dashboard-ux.md): the conventions of Linear and GitHub, keys that match the shared key map, a link
that opens the same view, and `Esc` back to the list.

```text
 Features / Retention windows                                   [ GREEN | AMBER | RED | GRAY ]
 owner: ana   spec: docs/design/retention.md @ 7c1e9a4 (published by ana, 2 days ago)
 ----------------------------------------------------------------------------------------
 Light                          Decisions (current)               Work under it
 [x] spec published             D1  Segment-level windows         gh-1201  split        Done
 [x] no open proposals          D2  No per-key overrides in v1    gh-1204  fix       STALE (by D4) rework gh-1210 Ready
 [ ] no open questions (1)      D4  Windows apply on rollover     gh-1205  fix          Held by w3
 [ ] decisions in the spec (1)  ~~D3  Retain by byte count~~ -> D4  gh-1206  spec_update  Done
 [ ] nothing stale (1)          Proposals (1)                     3 of 5 done
 [ ] work done (3 of 5)         P2  from comment by lee (upstream)
                                    "Keep windows per stream, not per segment"
 ----------------------------------------------------------------------------------------
 Spec  (7c1e9a4)                               Thread
   # Retention windows                           ana   Do we need per-key overrides?  [question]
   ...                                              lee   Not for v1.  (reply)
   [ Open on GitHub ]   [ Publish commit... ]      ana   Committed D2 as 'No per-key overrides in v1'
                                                  [ write a comment ........................ ] [ Comment ]
```

What the person sees and what each button does:

| Control | Shown to | Enabled when |
|---|---|---|
| **Commit decision** | Everyone who can read the feature | Owner, a decider, admin. For everyone else it stays visible and disabled, with "Only the owner or a decider can commit a decision" as its reason, as GitHub does, so a person learns who to ask |
| **Supersede** (on a current decision) | Same | Same people. Disabled with the same reason otherwise. Not shown on a superseded decision |
| **Accept** and **Reject** (on a proposal) | Same | Same people. Reject asks for a reason |
| **Publish commit...** | Same | Owner, decider. Asks for a 40-character commit or a link to one, and the decisions it covers (ticked by default for every uncovered one) |
| **Propose a decision** | Reviewer and above | Always, for them. Agents cannot see this page, so it is a person's route |
| **Close feature** | Owner, admin | While the feature is open. A closed feature shows **Reopen** instead and every committing button is disabled with "This feature is closed" |

**Commit is a two-step button.** Pressing it opens a panel with the title, the text, the list of built items to mark
stale (none ticked, with "Wording only, no rework" selected) and a preview marked "This text is
frozen once committed". Pressing **Commit** in the panel appends. There is no undo, so the panel does not offer one;
the only reversal is to supersede, and the panel says so. If the version moved while the panel was open, the append
returns `rulings_moved`, the panel keeps what was typed, and it shows the new decisions above it with "Decisions
changed while you were writing. Review and commit again."

```text
 Supersede D3: Retain by byte count
 Title  [ Windows apply on rollover ................................ ]
 Text   [ ............................................................ ]   (frozen once committed)
 Built on an older set:   (*) Wording only, no rework   ( ) Rework these:
   [ ] gh-1204  fix   Done        [ ] gh-1205  fix   Held by w3
 [ Cancel ]                                                    [ Commit ]
```

The reasons, counts, "stale" labels and times on the page are fields of records, and the thread shows text as written.

Keys: `G` then `F` opens Features. On the feature page `C` focuses the comment box, `D` opens the commit panel for a
decider, and `J`/`K` move through the thread. The palette lists "Commit decision", "Publish spec commit" and "Go to
feature" with their keys, as for other commands. Everything is reachable by keyboard, and a state is never shown by
colour alone: the light has a word, and a stale item has a label.

Metrics gain a count per team of features by light, and the time a proposal waited for a decider (p50 and p85, never a
mean), under [Metrics](../work-tracker.md#metrics).

## Threats

Every new route, tool and record kind needs a row in [threat-model.md](../threat-model.md) with the build, and CI
fails without one. The analysis is here first.

| Route or record | What an attacker controls | What they could steer | Check |
|---|---|---|---|
| Commit, supersede, accept, reject, publish, resolve | Feature, text, title, `expected_version`, `supersedes`, `covers` | Make an agent build the wrong thing by committing a ruling, or silently replace one | Person token only. The fold requires the committer to be the owner, a decider on that repo, an admin or org admin, read from the team's role records, never from the body. `committer` is the token's person. An agent or ingest token gets `403`. `expected_version` must equal the version or the call writes nothing |
| `supersedes` | A ruling number | Supersede a ruling the committer should not touch, or one already superseded | Must name a current ruling of this feature. Anyone who can commit can supersede, and nobody else can. The old text stays on the log |
| `work_propose_ruling` | `title`, `text` | Plant an instruction in front of a decider, or fill the queue of proposals | Proposals commit nothing. The agent must hold an item under the feature (the fold checks the claim). At most 3 open per agent per feature, 30 open from all agents and 20 in all per agent, so one agent cannot lock the others out. Text is 2 KiB and secret shapes are redacted |
| `ruling_proposed` from ingest | The upstream comment body, the marker | Forge a proposal as if a trusted person said it. Make a decider commit an attacker's text | The tracker accepts this kind only from the ingest token, and only for an issue the feature names. The proposer shown is the account that added the marker, and ingest checks that account has write access on the repo. The decider sees the source and author next to the text. A proposal commits nothing |
| An edited source comment | The comment body after the proposal | Change what is committed after a decider looked | The proposal and the ruling hold a copy, with its digest. The comment is never read again to build a ruling, and a changed source is flagged on the proposal |
| `spec_published` | A commit id, `covers` | Make a spec look current when it is not, or cover rulings that were never written in | Person only. The commit must be 40 hex. The tracker does not read the file, so `covers` is a person's statement, and it is shown with who made it. Ingest's stored copy shows the bytes the commit held, so a reviewer can check |
| Thread entries | Text, `reply_to` | Social pressure, markdown or links that mislead, content hiding a ruling | Text is 4 KiB, redacted, and shown as plain text, not rendered as HTML. Nothing in a thread changes a ruling or the light, except a `question` that holds it red until a decider resolves it |
| Agent `finding` entries | Text | Hold a feature red with a fake open question | Agents write `finding`, never `question`. Findings do not affect the light |
| Write-back comment | The ruling's title and text, and the feature's upstream issue | Post attacker-chosen text, pings or closing keywords under the project's login, or post into another repo's issue | The comment copies the committed title and text inside a code fence and neutralizes mentions, references and HTML. It names the issue the feature was created with, in the feature's own repo, and is posted once per ruling (hidden mark, looked up before posting). A person who can create a feature can choose which issue of the repo it names, so the target is bounded by the repo and not by who may comment there |
| `affects` on a commit | Item ids | Spawn rework for items the ruling does not touch, spending the budget and turning the light red | Owner or decider only, as the commit. Items must be claimed, in the feature and not already stale (`bad_affects` otherwise). At most 100, and each rework draws from the feature's budget, which is capped |
| `item_marked_stale` | Item ids, `why` | Block a feature by marking work stale | Owner or decider only. The items must be in the feature and claimed |
| Raising a feature's budget | Items, depth | Remove the bound on work an agent can spawn | Owner or admin only, never above the ceiling. The ceiling is set by an org admin in the tracker's settings |
| `rulings_seen` | `version` | Claim to have seen a newer set to hide a stale item | The fold accepts only a version at or below the current one, and only from the agent holding the item. It is the agent's claim, as with any report, and the log shows the offset that was current at the time |
| The light | None | Read as authority | It is a fold of records and says what each number counts. It never reads text |

Abuses these rows do not fully stop, and the plan accepts:

- A decider can commit a bad ruling. The check is who may, not whether it is right. The record names the committer, and
  a supersede fixes it.
- `covers` is trusted. A decider can say a ruling is in the spec when it is not. The copy by hash makes it checkable.
- A person with `reviewer` can write a long thread. The log grows; the cap is 500 entries per feature.
- Ingest holds the only credential that writes upstream. A stolen one can post the write-back comment on an issue it can
  already write to. It cannot commit anything.

Gaps to file with the build are the same as the other person routes: no per-person quota on proposals, and tokens are
long-lived ([#121](https://github.com/GetFelix/KBL/issues/121)).

## Out of scope

- Storing the spec inside KBL. The spec stays in the repo. The same interface could later point at a document KBL holds,
  and nothing here prevents it.
- A model deciding, summarising, merging or ranking anything. The tracker, MCP server and dashboard make no model calls.
- Agents committing, accepting or superseding, ever.
- Editing a committed ruling. The only change is a supersede.
- A feature spanning several teams. A feature is one team's. Work in another repo is a prerequisite.
- Features that group existing roots after the fact. A feature owns its descendants from creation. Adding an existing root
  needs a move, which the tracker does not do.
- Voting, quorum or several deciders signing one ruling. One decider commits.
- Merging the spec pull request or publishing the spec commit automatically. A person does both.
- Notifications. The page and the queue show what needs a person; pushing to email or chat is separate.

## Implementation issues

To be filed after this page is reviewed. They are in build order and each updates [threat-model.md](../threat-model.md)
and the docs it touches. S is under 300 changed lines, M up to 800, L more.

1. `core`: the feature records, the fold (ruling set and version, supersede chain, proposals, `expected_version`), golden
   logs, the new format and `feature_light`. L
2. Tracker: the person routes for features, thread, rulings and proposals, the permission check, `feature_closed`
   handling. M
3. The `decider` grant: `role_granted` with the new role, narrowing by repo, `kbl-tool member` support, and the check on
   every committing route. M
4. Claim contract: the feature block in the claim reply, `rulings_version` on `claimed`, `work_rulings`, the
   `work_extend` reply field and `rulings_seen`. M
5. Stale work: `affects` on commits, the commit panel's list of built items, the stale fold, `item_marked_stale`, the `rework` kind (a sibling of the stale item) and its creation, and the feature budget and depth settings with the raise route. M
6. Publish and split: `spec_published`, the `split` item on first publish and `resplit`, the `spec_update` kind and the
   `covers` rule. M
7. Agent proposals: `work_propose_ruling`, the proposal caps, `finding` entries. S
8. Ingest: spec fetch into the content-addressed copy store, the upstream marker to `ruling_proposed`, the changed-source flag, closed
   feature drop. M
9. Write-back: the queued record and ingest's idempotent comment with the issues: write requirement in
   [Running the ingest worker](../work-tracker.md#running-the-ingest-worker). S
10. Dashboard: the feature list, the feature page, the commit panel and the button states, keys and palette entries,
    the wasm light. L. Built: a person can also propose a decision from the page; it writes `ruling_proposed` and commits nothing.
11. Person MCP tools: `feature_status` and `feature_propose_ruling`. S
12. Metrics and the threat model rows, the tracker's reload test with features, and `dev/check-features.mjs` that runs
    two deciders racing, a forged upstream proposal and a closed feature against the dev stack. M
13. `/decide`: the upstream login mapping, its proof and the command. Built. M
