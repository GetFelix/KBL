# Upgrading KBL

How to move a running KBL (Kanban By Log, pronounced Kibble) to a newer build without losing work, how to go
back, and the record rules that make both safe.

## Upgrade

Upgrade in this order. No work is lost at any step.

1. **Tracker.** Stop the old tracker and start the new one. The new one takes
   the writer lease when the old one's runs out (15 seconds at most) and
   rebuilds its state from `work.events`. Calls to the tracker fail during
   that handover. A claim stands for 90 seconds without an extension, so
   agents keep the work they hold. Running more than one tracker, which
   removes the pause, is
   [#124](https://github.com/GetFelix/KBL/issues/124).
2. **Ingest and `kbl-mcp`.** Any order, any pace. They only call the
   tracker's routes, and a newer tracker serves every older caller, with one
   exception: an ingest worker in a worker group (`tracker.group`) built before
   per-source state holds its leases but sends no epoch, so the newer tracker
   refuses its records about leased sources with `stale_lease` until it is
   upgraded. A newer ingest needs the newer tracker. On first start it splits
   its saved state by source and deletes the old blob, so stop every worker of
   a connection before starting the new ones: an older worker would start over
   from nothing.
3. **Dashboard.** Publish the new page. Open pages keep working until they
   reload.
4. **Raise the format**, if the release notes say the release has a new one.
   Do this last, when nothing older is left running:

   ```bash
   curl -X POST "$TRACKER/v1/work/records" \
     -H "authorization: Bearer $PERSON_TOKEN" -H 'content-type: application/json' \
     -d '{"record": {"kind": "format_raised", "to": 3}}'
   ```

   Features that need the new format are refused with `format` until then.
   Everything else works without it. With [teams](design.md#teams) each team
   has its own log, so raise each one, at
   `$TRACKER/v1/teams/<team>/work/records`. The formats so far are under
   [Formats](#formats).

You may skip releases: any older build can be upgraded to any newer one.

**Before the first raise, check for builds from before formats.** A build
older than the one that added formats does not know `v`. It ignores the
field, reads a newer record as format 1 and carries on with a wrong state. It
does not stop. The tracker cannot see which builds are reading the log, so
this is on you: before raising the format for the first time, make sure no
such tracker is running or set to restart, and that every open dashboard page
has been reloaded since the upgrade. Every build from this one on stops by
itself.

## Go back

Until step 4 you can go back to the old build at any time, in the reverse
order. Nothing the new build wrote is beyond the old one.

After the format is raised you cannot go below a build that reads it. An older
tracker refuses to start on that log and says which offset stopped it, without
taking the writer lease, so it does not keep a newer tracker out. An older
dashboard page stops and asks for a reload. Neither one skips the record and
carries on. This holds for builds that have formats; a build from before
them misreads the log instead, as the warning above says.

The format never goes down. To undo a raise, restore a backup taken before it.

A [local installation](quick-start.md#keeping-kbl-between-starts) does these
steps with `dev/local.sh upgrade`: it pauses new claims
(`POST /v1/work/claims/pause`), waits for held items to finish or hands them
off, records the running build and format, backs the log up, and switches the
pins. `dev/local.sh rollback` checks the format first, and refuses after a
raise the earlier build cannot read.

## What a format is

Every record on `work.events` has a format, a whole number in its `v` field.
A record with no `v` is format 1. That is every record written before formats
existed, and format 1 is frozen: its records are written without `v`, byte for
byte as before.

Each build has one number, `FORMAT` in `core/src/work.rs`: the highest format
it reads and writes. It reads every format from 1 up to that. Today `FORMAT`
is 66.

A log with no records starts at `FORMAT`: the tracker writes the raise as the
log's first record when it starts on an empty log, so a new stack needs no
raise by hand. A log that already has records keeps its format until a person
raises it, because an older build may still be reading it. `GET /v1/me` shows
each team's `log_format` beside `current_format`, and `dev/quickstart.sh`
prints both and the command to raise a log that is behind.

A refusal for the format says what the record needs and where the log is, for
example `refused: format: worker_started needs log format 21, this log is at
13; a person raises it with format_raised (see docs/upgrades.md#formats)`.
`supervise_status` shows the same text as `paused_because` when launches pause
on it.

### Formats

| Format | Adds | What waits for the raise |
|---|---|---|
| 1 | Every record written before formats existed | Nothing |
| 2 | `returned_to_scope`: an issue that matches its intake rule again leaves Needs you | Until the raise, an item whose issue comes back into scope stays in Needs you, as it did before. Ingest writes the record at its next reconcile after the raise, or sooner if the issue changes |
| 3 | `prerequisite` with `triage`: the agent triaging an item posts work another repo must do first, and the item waits on it before anyone builds | Until the raise, a prerequisite posted while holding a triage item is refused with `format`. Agents still find the work while building, as before |
| 4 | No record or field: a redo on an item whose pull request has a failed check outranks the failed check while the redo waits or its attempt is not done, if the item's newest note is newer than the `pr_status` that reported the failure. The item is Ready, an agent gets the redo while the checks are still red, and a released or lapsed claim on it can be retried. If the checks fail again, the item waits until a person writes a new note on it; no new redo is needed | Until the raise, such a redo waits in Needs you until the checks turn green, and its claim is refused with `not_ready`. After it, an item with no note newer than the failure also waits, for a note or for green. The tracker asks for a newer note only when the checks are already red as the redo is written, so a redo made while they were running can have none |
| 5 | No record or field: a `prerequisite` with `existing` and `done_when: released` may name an item closed as merged or completed that has no release yet, and the item waits for that release. A later prerequisite on the same link that asks only for the merge keeps the earlier ask for the release, and the tracker answers it without writing a record, so a retry with `merged` after `released` is no longer invalid. | Until the raise, such a prerequisite is refused with `closed`, so the agent posts a new one, a later `merged` ask on the link drops the wait for the release, a retry with `merged` after `released` is invalid |
| 6 | No record or field: `imported` may name an existing open prerequisite that a person accepted after the raise, with an issue in the repo it targets and no upstream issue yet. The item becomes an imported root, so ingest can open the upstream issue for it ([work tracker](work-tracker.md#prerequisites-become-upstream-issues)) | Until the raise, `imported` on an existing item is refused as `duplicate` and the tracker lists no prerequisites for ingest, so nothing is opened. An acceptance from before the raise does not count; a person accepts again |
| 7 | `flagged`: a person moves an item into or out of Needs you ([work tracker](work-tracker.md#flagging-an-item-for-a-person)) | Until the raise, `POST /v1/work/flag` and `/v1/work/unflag` are refused with `format` |
| 8 | Spend as usage: `done`, `released`, `gave_up`, `question` and `prerequisite` carry `usage` per model and `floor_micros` instead of a reported `cost_micros`, and `price_set` prices a model's unit ([work tracker](work-tracker.md#cost-and-spend)). The fold prices usage when it folds. From the raise, a report with `cost_micros` above 0 is refused with `bad_usage`; the tracker's routes refuse one above 0 on any format | Until the raise, the tracker writes each report as before, with the floor as its `cost_micros`, and drops the usage it was sent. `POST /v1/work/prices` is refused with `format` |
| 9 | `price_set` with `as_of`: the day the price table was copied. The fold refuses a day that is not a real `YYYY-MM-DD` as `bad_price` | Until the raise, `POST /v1/work/prices` refuses a price with `as_of` as `format`; a price without it is format 8 and unchanged |
| 10 | `retried`, `snoozed`, `parked` and `unblocked`: the card actions a person takes on My queue ([work tracker](work-tracker.md#card-actions-on-my-queue)). The fold hides a snoozed or parked item from My queue while the wait they hid continues | Until the raise, `POST /v1/work/retry`, `/snooze`, `/park`, `/unpark` and `/unblock` are refused with `format`. A reader below 10 stops at the raise itself, so it never folds a card action as an unknown kind |
| 11 | `review_requested`, `changes_requested`, `merge_marked` and `summary_rated`: a person's moves on a pull request and on the agent's summary ([work tracker](work-tracker.md#review-actions-and-summary-marks)). The fold keeps the ask and the send-back on the item, closes a merged request's item as merged, and keeps the latest mark per attempt | Until the raise, `POST /v1/work/request-review`, `/request-changes`, `/mark-merged` and `/rate-summary` are refused with `format`. A reader below 11 stops at the raise itself, so it never folds one as an unknown kind |
| 12 | `taken`, `reassigned` and `steered`: an item's assignee and a note to the agent holding it ([work tracker](work-tracker.md#assignees)). The fold keeps `assignee` on the item and holds an unheld item with a person assignee out of Ready, in Needs you as `taken`. An agent assignee is refused as `bad_assignee` | Until the raise, `POST /v1/work/take`, `/reassign` and `/steer` are refused with `format`. A reader below 12 stops at the raise itself, so it never lets an agent claim an item a person took |
| 14 | A question ends the asker's hold at no cost to its tries, and a plain answer sends the item itself back to Ready with `question` and `answer` in its context. `released` may carry `why`: `waits_on_person` or `waits_on_outside` uses no try and moves the item into Needs you (`flagged`) until a person moves it out. An agent whose claim lapsed may still ask, or release as a wait, once, until anyone claims the item again ([work tracker](work-tracker.md#questions-and-waits-free-the-agent)) | Until the raise, a question keeps the hold and an answer starts a resume item, as before; a `released` with a wait is refused with `format`. A reader below 14 stops at the raise |
| 15 | `claimed` with `direct: true`: the tracker handed the item over from its state, with no ready record behind it, for a filtered claim or one among several roots ([work tracker](work-tracker.md#assignees)). A restart reads the flag to keep such a hold | Until the raise, a filtered `work_next` is refused with `needs_format_15`, a lane with several roots is polled in its own order with no fairness across roots, and only an item assigned to its claimer is claimed directly. A reader below 15 stops at the first flagged claim |
| 16 | `block_set` and `block_cleared`: a person holds an item back from every claim until a time or on a named resource, with a reason, and lifts it ([work tracker](work-tracker.md#blocking-an-item)). The fold refuses a claim on an item whose block still holds as `blocked`; a time ends a block with no record, judged at the claim's own time | Until the raise, `POST /v1/work/block` and `/lift-block` are refused with `format`. A reader below 16 stops at the first block record, so it never hands out a blocked item |
| 17 | `edited` carrying `depends_on`, `split` or the `proposal` offset: a person adjusts the dependencies and split titles in triage's answer for an item nobody has accepted ([work tracker](work-tracker.md#adjusting-triages-advice)). The edit names the answer it read and is refused as `stale_proposal` once triage has answered again. A plain title or tier edit stays format 1 | Until the raise, an edit with any of those fields is refused with `format`, and the dashboard hides the editor. A reader below 17 stops at the first such edit, so it never applies one without the check on the answer |
| 13 | No record or field: `reassigned` may name an agent, `{"agent": "w1"}`. The fold then refuses `claimed` by any other agent as `not_assignee`, and the tracker may write `reassigned` to nobody for an agent assignee that went away ([work tracker](work-tracker.md#assignees)) | Until the raise, an agent assignee is refused as `bad_assignee`, as before. A reader below 13 stops at the raise itself, so it never lets another agent claim an agent's item |
| 18 | `related` and `unrelated`, and `related` on a triage answer: a soft link between two items that never holds either back ([work tracker](work-tracker.md#related-items)). The fold keeps the relation both ways and shows it on both items. Only a person writes `related` or `unrelated`; an agent proposes one through its triage answer | Until the raise, `POST /v1/work/relate` and `/unrelate` are refused with `format`, and `work_triage` with `related` is refused with `needs_format_18`; a triage answer without it is unchanged. A reader below 18 stops at the first relation |
| 19 | Upstream `labels` and `milestone` on `imported` and on an `edited` the tracker writes for ingest; `item_type`, `area` and `size` on `triaged`, on a person's `edited` and on an `edited` a rule's label map writes; a `vocabulary` on `rules_set`. The fold keeps them on the item, refuses a type or area outside the team's vocabulary (`bad_class`; sizes default to S, M and L) and never lets triage or a rule replace a person's value ([work tracker](work-tracker.md#labels-milestone-type-area-and-size)) | Until the raise, ingest imports an issue without its labels and milestone and writes them as an edit after the raise, and `POST /v1/work/classify` and a vocabulary are refused with `format`. A reader below 19 stops at the first record that uses a new field, so it never claims against a filter it cannot read |
| 20 | `needs` on `triaged` and on an `edited` (a person's, or the tracker's for an intake rule's `label_needs`), a `needs` list in a `rules_set` vocabulary, and `resource_lifted`: one record that ends every block still holding on a named resource. The fold keeps a root's needs with who chose them, refuses a value outside the vocabulary (`bad_class`), and `work_next` and `work_peek` hand an agent only work whose needs its declared `capabilities` cover ([work tracker](work-tracker.md#what-the-work-needs-and-what-an-agent-can-do)) | Until the raise, `needs`, a vocabulary with needs and `POST /v1/work/lift-resource` are refused with `format`, and a call with `capabilities` is as before because no item needs anything. A reader below 20 stops at the first such record, so it never hands out an item against needs it cannot read |
| 21 | Delegated workers: `worker_started` and `worker_stopped`, and `sup` (the supervisor) on every record a worker writes. The fold refuses a worker record without its live supervisor, a worker that starts workers, and a name or token hash used before (`bad_worker`, `duplicate`) ([supervise](design/supervise.md)) | Until the raise, `POST /v1/work/workers` is refused with `format`, so no worker token exists. A reader below 21 stops at the raise |
| 22 | The flake list and its re-runs: `flake_set` and `flake_cleared` (a person) and `flake_retried` (ingest). The fold keeps entries by name with a hit count, and records a passed re-run on the item; it refuses a re-run of an entry that is not on the list (`bad_flake`) ([work tracker](work-tracker.md#known-flaky-checks)) | Until the raise, `POST /v1/work/flakes` and `POST /v1/work/flakes/clear` are refused with `format`, so the list stays empty and no check is re-run. A reader below 22 stops at the raise |
| 23 | `check_failed` (ingest): a failed check with the end of its job log, once per request, check and head commit. With `fix`, which only the tracker sets under `auto_fix_tries`, the fold opens a `fix_check` child; a red check with an open `fix_check` for it is not Needs you, and green checks close the fix (a held one when its agent lets go). It refuses a check the last status does not show failing (`not_failing`) and a repeat (`duplicate`) ([work tracker](work-tracker.md#failed-checks-become-fix-work)) | Until the raise, `check_failed` is refused with `format`, so every red check goes to Needs you as before. A reader below 23 stops at the raise |
| 24 | `worker_finished`: a hosted worker's own report that it is done ([supervise](design/supervise.md#hook-workers-that-finish)). Only the worker writes it, with its supervisor on the record; the fold ends the worker as a stop does, so its token dies and its name is never reused. Anyone else's is refused (`actor_not_allowed`, `bad_worker`) | Until the raise, `POST /v1/work/workers/finish` is refused with `format`, and a hook worker counts as live until its supervisor stops it. A reader below 24 stops at the raise |
| 25 | The triage policy ([work tracker](work-tracker.md#accepting-routine-triage-by-policy)): `accepted` with `admitted_by`, which only the tracker writes for a rule, `intake_tier`, the tracker's record of an intake rule's tier for an admitted root, and `admission_undone`, a person's take-back of such an acceptance. An `accepted` with `admitted_by` before the raise is refused (`format`), and so is `admission_undone` | Until the raise the tracker runs no rule, so every triage waits for a person as before, and `POST /v1/work/proposals/undo-admission` is refused with `format`. A reader below 25 stops at the raise |
| 26 | `worker_alive`: a supervisor's note that the processes of some of its own live workers are running ([supervise](design/supervise.md#heartbeat)). Only the supervisor's agent token writes it. The fold sets the worker's `alive_ms` and refuses the whole note when a name is not a live worker of that supervisor, the list is empty or over 64, or a worker or a person wrote it (`bad_worker`, `actor_not_allowed`) | Until the raise, `POST /v1/work/workers/alive` is refused with `format`, a supervisor ignores that, and the dashboard shows no heartbeat. A reader below 26 stops at the raise |
| 27 | No record or field: a `triaged` that marks an item `unclear` frees the agent that holds that item, as any question does. The hold ends, the claim it used is given back, and the item waits in Needs you. A person can accept an item before its triage ends, so an agent may already hold it ([work tracker](work-tracker.md#questions-and-waits-free-the-agent)) | Until the raise, the holder keeps the item while the question is open, so the item is both held and waiting on a person. A reader below 27 stops at the raise |
| 28 | `main_status` (ingest): a repo's default branch turned `green` or `red`, with the head commit and, for red, the failing check, its link and the end of its log. A red with no open `fix_main` for the repo opens one accepted `fix_main` root with the roots merged since the last green as suspects; green closes it (a held one when its agent lets go). Only a change is kept (`no_change`) ([work tracker](work-tracker.md#a-red-default-branch-becomes-fix-work)) | Until the raise, `main_status` is refused with `format` and ingest tries again each poll, so no `fix_main` is opened and the dashboard shows no default branch. A reader below 28 stops at the raise |
| 29 | `mergeable` on `pr_status` (`clean` or `conflicting`; none while upstream computes it), `semantic_conflict` on `check_failed`, and the `update_branch` work kind. A tracker-written status that shows the open request conflicting opens one accepted `update_branch` child when none is open for that request; mergeable and green, or a request no longer open, closes it (a held one when its agent lets go). A `semantic_conflict` failure tags its `fix_check` ([work tracker](work-tracker.md#a-stalled-pull-request-becomes-update-work)) | Until the raise, a status with `mergeable` and a tagged failure are refused with `format`; ingest writes them without the field, so no `update_branch` opens and no fix is tagged. A reader below 29 stops at the raise |
| 30 | Feature spaces ([design](design/feature-spaces.md#records)): the `feature` work kind and seventeen records: thirteen a person writes, two of which an agent may also write, and four only ingest writes. `feature_created` makes a feature root with its own budget that is never claimed. `spec_linked` and `spec_published` name the spec and the commits published from it. `thread_entry` and `thread_resolved` keep its thread. `ruling_committed`, `ruling_proposed`, `proposal_accepted` and `proposal_rejected` keep its rulings and proposals, and `feature_owner_set`, `feature_closed` and `feature_reopened` its owner and whether it is open. `claimed` may carry `rulings_version`, the set an item under a feature was handed, and an agent holding that item writes `rulings_seen` to move the version up; the fold refuses a version the set has not reached or one below the item's own. `ruling_committed` may carry `affects`, built items the ruling invalidates, and `item_marked_stale` marks items by hand: each item turns stale and gets a `rework` item beside it, and a list the fold refuses (`bad_affects`, `over_budget`) commits nothing. `spec_published` may carry `resplit`, and the `spec_update` work kind is new: the first commit published after a link, or one sent with `resplit`, opens a `split` item under the feature, and a ruling committed with a spec linked opens a `spec_update`; the fold creates both, paid from the feature's budget, and refuses `proposed` for a `spec_update`. `ruling_proposed` and `thread_entry` may carry a `source` naming an agent, the item it holds and the attempt, and `thread_entry` has the `finding` kind: an agent holding an item under the feature may write a proposal (at most 3 open each) or a finding (at most 5 an attempt), and the fold refuses a source that is not the writer's hold, and a `finding` or a source from anyone else. The fold keeps the ruling set and its version (the offset of the last commit), refuses a commit whose `expected_version` is not the version (`rulings_moved`) and a supersede of a ruling that is not current (`not_current`), and computes the feature's light. Ingest writes as the tracker: `ruling_proposed` may carry an `upstream` source (the comment's id, author and link, the account that marked it and the digest of its body), which only ingest's actor may write, and two kinds are new, `spec_fetched` (the digest of the stored copy of a published commit's file) and `proposal_source_changed` (an upstream proposal's comment was edited or deleted). The write-back of a committed ruling to the feature's upstream issue adds three records: `ruling_committed` on a feature with an upstream issue queues one in the fold, ingest writes `writeback_posted` (the comment's link) or `writeback_failed` (a reason), and a person writes `writeback_retried` to queue a failed one again, at most 5 times for a ruling. The folded state gains a `digest` on a published commit, a `source_change` on a proposal and a `writebacks` list on a feature. `/decide` from an upstream comment adds four records: `login_challenge` and `login_unmapped` (a person), `login_mapped` (the tracker with a proof, or an org admin without) and `decide_handled` (the tracker's note of a command and its outcome). A ruling gains `via` (the comment that committed it), a proposal `at_ms`, a feature `decides`, and the state `logins` and `login_challenges` | Until the raise, every feature record is refused with `format`. A reader below 30 stops at the raise Login mappings are keyed by the upstream numeric account id (`login_mapped` carries `user_id`, `login_unmapped` names it, `decide_handled` carries it), and `commands_read`, written only by ingest, saves the id of the newest upstream comment such that it and every older one reached a final outcome. |
| 31 | A feature's docs ([design](design/spec-editor.md#records)): eleven records a person writes. `doc_linked` and `doc_unlinked` link a repo file (kind `spec`, `design`, `component`, `api`, `model` or `flow`) to a feature, numbered from 1 and never reused. `doc_rel_added` and `doc_rel_removed` add typed links between two docs. `item_doc_linked` and `item_doc_unlinked` say an item under the feature changes or reads a doc. `edge_added` and `edge_removed` write a hard edge by hand, with who and why, beside `depends_on`. `dependency_dismissed` and `dependency_restored` set aside a derived edge and bring it back. `analysis_requested` counts a person's ask for an analysis. `ruling_proposed` may carry `section`, the heading or JSON pointer it is about. The fold derives edges from the links: an item that reads a doc waits for each item that changes it, and an item that links a doc waits for each item that changes a doc that one depends on through a rel (a hop of one). Two items that change one doc get an overlap and no edge. Derived edges are placed in a fixed order after the hard ones, skip any that would close a cycle, and stop at 20 for one item. They hold work back as `depends_on` does and never take away a held claim. The light turns red while a derived edge between unfinished items is skipped or left out, or a doc's newest read failed. A folded state gains `derived_edges`, and a feature gains `docs` once it links one: a state of a log that links no doc is byte for byte what it was. The `analysis` work kind and three records are new too: the first publish of a spec and `analysis_requested` open an `analysis` item under the feature when none is open, paid from its budget, and `proposed` refuses one (`feature_item`). `analysis_proposed`, written by the agent holding that item, proposes an edge, an item's doc link, a doc, a rel or a code link, and binds nothing; `analysis_accepted` checks it again and adds what it proposes, naming it, and `analysis_rejected` turns it down with a reason. An open edge proposal that a derived edge already makes is confirmed and adds nothing. A feature's `docs` gains `proposals`. Saving a doc as a pull request ([design](design/spec-editor.md#saving-as-a-pull-request)) adds three: `doc_save_requested` (a person's, written when GitHub sends the browser back, with the base commit and the digest of the text, never the text), and `doc_saved` (the pull request and its head) or `doc_save_failed` (`conflict`, `no_access`, `no_grant`, `expired` or `refused`), which only the tracker writes. The fold refuses a second pending save of a doc (`too_many_open`) and an `update_pr` with no pull request to add to, and a doc gains `save` and `pr`. Four records link work to code ([design](design/spec-editor.md#call-graph)): `item_code_linked` and `item_code_unlinked` say an item changes or reads a symbol of a repo, `code_index_read` records the call graph ingest read for a repo's default-branch commit or why the read failed, and `code_analysis_read` records the edges and overlaps worked out from a feature's links and that graph. The fold derives `calls` edges from an analysis made for the links and index in force, by the same rules as the doc edges, and accepting a proposed code link now links the symbol. A folded state gains `code_indexes`, and a feature's `docs` gains `item_code`, `code_version` and `code`, each only once used | Until the raise, every doc record is refused with `format`, and a `ruling_proposed` with `section` is refused too. `doc_read`, the tracker's record of what ingest read from a linked file, is a twelfth record of the same format. A reader below 31 stops at the raise, so no older build folds a doc record as an unknown kind or ignores `section`. An older tracker also refuses to start on a raised log and names the offset. Nothing derives from a log that never raised: all of formats 1 to 30 fold to the same state as before, pinned by their golden states |
| 32 | `project` on `worker_started`: the project (`{source, repo}`) a supervised worker is bound to ([design](design/kbl-builds-kbl.md#claim-and-restart-invariants)). The tracker holds the worker to it on every claim and peek, comparing source and repo, and refuses a `repo` filter for another project and a pull request in another repo. A worker's folded state gains `project` when it has one. The source must be `github`, `gitlab` or `ado` and the repo an `owner/name` (`bad_worker` otherwise) | Until the raise, a `worker_started` with `project` is refused with `format`; one without it is a format 21 record as before, so an unbound worker starts on any log. A supervisor with a `project` pauses its pool instead of starting a worker unbound. A reader below 32 stops at the raise, so no older tracker hands a bound worker another project's work. Formats 1 to 31 fold to the same state as before, pinned by their golden states |
| 33 | `procedure` on `claimed`: the name and revision of the work procedure the claimer's client attached for the item's kind ([design](design/kbl-builds-kbl.md#deliver-skills-at-the-point-of-work)). The fold refuses a name or revision out of shape (`bad_procedure`) and keeps the latest try's on the attempt. A claim with no procedure needs no new format, and the tracker records none on a log below 33, so older logs claim as before. |
| 34 | `pool_requested` and `pool_acknowledged`: a person asks a project's supervisor for a number of workers from the dashboard, and the supervisor answers once ([design](design/kbl-builds-kbl.md#from-start-agents-to-a-running-worker)). The fold refuses a request id already recorded (`duplicate`), a request from anyone but a person, and an answer from anyone but the named supervisor or to a request that is not its latest open one (`bad_pool`). A log below 34 refuses the request with the format message, so a page newer than its tracker says how to raise it; supervisors keep working as before. |
| 35 | `check_evidence` (ingest, through the tracker): each counted check's result on a pull request's head commit, `passed`, `failed` or `not_run`, once all have one ([work tracker](work-tracker.md#check-evidence-on-the-head-commit)), and `head` on `review_verdict`: the commit the review read. The fold refuses evidence an agent or a person writes, evidence for a request the root does not report (`wrong_pr`), and a verdict on a head other than the one CI last settled on (`stale_head`). `merge_ready` needs green evidence on the verdict's head, and green evidence on a newer head after a merge verdict opens one fresh final review | Until the raise, ingest's evidence is refused with `format` and it stops offering it for the poll; `merge_ready` and verdicts work as before. After the raise, a merge verdict given before it names no head, so it no longer reads as `merge_ready`: the next green evidence on the request opens a fresh final review, and its verdict makes the request ready again. Reviewers whose tool sends `head` need a tracker on this format |
| 36 | `ci` on `rules_set` (a person): the CI check that runs each rules command ([work tracker](work-tracker.md#standing-rules)). The fold refuses a mapping for a command the record does not list, or an empty or over-long name, as `bad_check`. `merge_ready` needs every mapped check `passed` in the check evidence on the reviewed head | Until the raise, a `rules_set` with `ci` is refused with `format`; rules without it work as before. After the raise, rules without `ci` change nothing, so `merge_ready` moves only for repos and roots a person maps |
| 37 | `scenarios_set` (a person): the holdout acceptance scenarios of a root or a feature, each a name and a text the building agents never read, and `scenario_result` (the holder of a verify review): `passed`, `failed` or `unknown` for one scenario on one head ([work tracker](work-tracker.md#holdout-scenarios)). Green check evidence after a final review opens one verify review per root, request and head; a failure opens a fix that names the scenario only. The fold refuses scenarios from anyone but a person, a result on another head (`stale_head`), a name not in the current scenarios (`bad_scenario`) and a second result for one scenario (`duplicate`). `merge_ready` needs every scenario `passed` on the reviewed head | Until the raise, both records are refused with `format` and no verify review opens; `merge_ready` works as before. After the raise, roots with no scenarios change nothing, so `merge_ready` moves only for roots and features a person gives scenarios |
| 38 | `lanes_set` (a person): a repo's risk-lane rules, globs and labels that put a request in the low, medium or high lane, and the lane an unmatched path takes; and `pr_changes` (ingest, through the tracker): the paths and labels of a request's head, cut at 300 paths with `truncated` ([work tracker](work-tracker.md#risk-lanes)). The fold refuses lane rules from anyone but a person, an empty rule or a glob that names no path (`bad_lane`), changes from anyone but the tracker, and changes for a request the root does not report (`wrong_pr`). Shadow only: each open root shows its lane and whether a low-lane auto-merge would take it, and a merged root keeps both; `merge_ready`, claims and arming do not change | Until the raise, both records are refused with `format` and ingest stops listing files for the poll; nothing else changes. After the raise, a repo with no rules puts every request in the high lane, and a merge records its lane only from then on, so earlier merges count in no lane |
| 39 | `environment` on `worker_started`: where a supervisor ran the worker, `{kind: "container", image, network}` for a container, or `{kind: "host"}` ([supervise](design/supervise.md#environments-format-39-built)). The fold refuses a container with no image, an image not pinned by its `sha256` digest, an image over 255 bytes, no network, `host` or a network name that is not plain, and a host that names either (`bad_worker`). A worker's folded state, `GET /v1/work/workers` and the page's `workers_json` gain `environment` when it has one | Until the raise, a `worker_started` with `environment` is refused with `format`; one without it is a format 21 or 32 record as before, so a host worker starts on any log. A supervisor with a container profile pauses its pool instead of starting a container worker unrecorded. A reader below 39 stops at the raise. Formats 1 to 38 fold to the same state as before, pinned by their golden states |
| 40 | `retro_set` (a person): a repo's retro threshold, 1 to 50 signals, or `off`; `retro_proposed` (the holder of a `retro` item): one rules text, check or procedure edit, why and the signals it rests on; `retro_accepted` and `retro_rejected` (a person) ([work tracker](work-tracker.md#retro)). The fold counts each repo's failed or sent-back attempts, rework, summaries marked not accurate, fix or defer findings, failed rules checks and logged refusals, and at the threshold, 5 unless set, opens one `retro` root for the repo, at most one open a repo and 20 a team. An accepted rules or check proposal is the repo's rules from that record. The fold refuses the settings and the decisions from anyone but a person, a proposal from anyone but the holder, a signal the retro does not list (`bad_retro`), and a rules text proposal whose repo text has moved (`stale_proposal`) | Until the raise, the four records are refused with `format`, nothing is counted and no retro opens. After the raise, counting starts from the raise, so failures logged before it never open a retro, and repos whose rules no retro touches keep the same rules version. A reader below 40 stops at the raise. Formats 1 to 39 fold to the same state as before, pinned by their golden states |
| 41 | `usage_reported` (the tracker): what the holder of an item used so far, sent with each claim extension and logged when it rose, at most once a minute per claim; and `released` with reason `over_budget` (the tracker): the claim it ended at an extension because the root's cost budget is spent ([work tracker](work-tracker.md#usage-as-the-claim-goes)). The fold charges the rise over the claim's highest counts against the root's budget, with no floor, and the report that ends or pauses the claim only the usage beyond them and its floor less what they charged; a lower count charges nothing. It refuses `usage_reported` from anyone but the tracker, for an attempt the item is not held on (`not_held`, `wrong_attempt`), and with usage a report could not carry (`bad_usage`). The tracker's `over_budget` release gives the try back and puts the root in Needs you as over budget | Until the raise, `usage_reported` is refused with `format`, the tracker ignores usage on an extension and never refuses one for the budget, and a release with reason `over_budget` is an ordinary one. After it, a `kbl-mcp` that sends no usage on its extensions is charged at the claim's end as before, but once the root's cost budget is spent its next extension ends the claim. A reader below 41 stops at the raise. Formats 1 to 40 fold to the same state as before, pinned by their golden states |
| 42 | `doc_pr_read` (ingest, through the tracker): where the pull request a doc was last saved to stands, `open`, `merged` with its merge commit, or `closed` without merging ([spec editor](design/spec-editor.md#saving-as-a-pull-request)). The fold refuses it for a pull request other than the one the doc was last saved to (`wrong_pr`), with a merge commit that is not a commit or not on a merge (`bad_spec`), and the same phase twice (`no_change`). A save to the pull request again takes the phase away, and a `doc_save_requested` with `update_pr` for a merged or closed one is refused with `unknown_entry` | Until the raise, `doc_pr_read` is refused with `format`, ingest reads no pull request a doc was saved to, and the editor says PR open until ingest reads the head. After it, a save after a merge or a close opens a new pull request from a new branch. A reader below 42 stops at the raise. Formats 1 to 41 fold to the same state as before, pinned by their golden states |
| 43 | `proofs` and `unproven` on a Markdown `doc_read` summary (ingest, through the tracker): the proofs a spec's `kbl` markers name, `check:NAME` or `scenario:"NAME"`, and the sections that state a requirement (`MUST`, `SHALL`, `REQUIRED`) with no proof in them or above them ([spec editor](design/spec-editor.md#requirements-and-their-proof)). The fold marks a read made after the raise `gated`, and `spec_published` is refused with `spec_unread` without a gated read of that commit of the spec file, `unproven` while it lists an unproven section, and `unknown_proof` for a scenario the feature does not have | Until the raise there is no gate: the tracker drops `proofs` and `unproven` from ingest's reads, so they land at the log's format, and a commit publishes as before. After it, the tracker reports every doc as unread once, ingest reads it again, and a spec publishes only once that read is ready. Raise it after the specs in use name their proofs, or publishing stops until they do. A reader below 43 stops at the raise. Formats 1 to 42 fold to the same state as before, pinned by their golden states |
| 44 | `plan_approved` (a person, through `features/plan/approve`): the owner or a decider approves the plan a feature's `split` posted ([Approving the plan](design/feature-spaces.md#approving-the-plan)). The fold marks a `split` a publish opens after the raise `gated`: the items its agent posts are Blocked while it is open, the agent completes it with them still open, and it waits in Needs you as `plan_waiting` until `plan_approved` closes it or a person closes it, which cancels them. It refuses `plan_approved` for an item that is not a gated split of the feature (`outside_feature`, `no_plan`), a closed split (`closed`) and one whose agent has not finished (`not_ready`) | Until the raise, `plan_approved` is refused with `format` and a publish opens a split whose items run at once. After it, nothing a split posts runs until a decider approves it, so a team that leaves splits unattended raises it when someone will watch the feature pages. A split opened before the raise is not gated. A reader below 44 stops at the raise. Formats 1 to 43 fold to the same state as before, pinned by their golden states |
| 45 | No new record. `check_failed` (the tracker) is recorded with `inherited`, the repo's open `fix_main`, when the default branch's last `main_status` is red on the same check, and then opens no `fix_check` and uses no fix try. While that `fix_main` is open on a red branch the root is not in Needs you for the failure. A green `main_status` opens an `update_branch` with `main_green` on each root still red on a check it inherited from that branch ([work tracker](work-tracker.md#failures-inherited-from-the-default-branch)) | Until the raise, a failure main shares opens fix work as before. After it, such a failure waits for `fix_main`, and the request is brought up to date once main is green. A reader below 45 stops at the raise. Formats 1 to 44 fold to the same state as before, pinned by their golden states |
| 46 | `budget_set` (a person) may carry `asks`, the questions the tree may still put to a person; `decision` (the holder) may carry `assumed: true` ([work tracker](work-tracker.md#the-ask-budget-and-assumptions)). Each `question` under a root with a budget draws one ask, 5 unless set, and is refused as `asks_spent` when none is left. An assumed decision is listed on its root, the first 20 with their texts cut, and counted | Until the raise, the two fields are refused with `format` and questions are not counted. After it, counting starts from the raise, so questions asked before it do not use the budget. A reader below 46 stops at the raise. Formats 1 to 45 fold to the same state as before, pinned by their golden states |
| 47 | `review_checks_set` (a person): a repo's review checks, each a name, path globs, an optional reviewer tier and what to look for ([work tracker](work-tracker.md#review-checks)). When `pr_changes` lands, the fold opens a `review` of pass `check` under the root for each check a changed path matches, once per request and check, at most 4 a request and 12 a root, and the request's open final review waits on each. The fold refuses the record from anyone but a person, a check it cannot read (`bad_review_check`), and a `proposed` review of pass `check`, which only the fold opens | Until the raise, the record is refused with `format` and no check review opens. After it, checks apply from the next `pr_changes`, so a request whose changes were recorded before the raise gets its checks only when a new head is read. A reader below 47 stops at the raise. Formats 1 to 46 fold to the same state as before, pinned by their golden states |
| 48 | No new record. A `check_failed` whose check later passes on the same head in a `check_evidence` is marked `flipped`, and the fold counts the flip for that check in its repo (`check_flips`, at most 200 checks with their last 5 heads). A check with 2 flips that is not on the flake list is a suspect: `GET /v1/work/flakes` lists it, a new `check_failed` for it records `flips` and its `fix_check` is told to re-run first, and a flipped failure's `fix_check` uses no fix try. `flake_cleared` resets the cleared check's flips ([work tracker](work-tracker.md#flake-suspects)) | Until the raise, nothing is counted. After it, counting starts from the raise, so flips before it are not seen. A reader below 48 stops at the raise. Formats 1 to 47 fold to the same state as before, pinned by their golden states |
| 49 | `imported` may carry `outside: true`, written by ingest when a GitHub issue's author has no write access to its repo. The fold marks the root `outside_author` and, until a person accepts it, refuses an `accepted` or a triage or augment `proposed` under it from anyone but a person (`outside_author`); the triage policy never accepts it. A rule's `outside_authors: "admit"` turns the gate off ([work tracker](work-tracker.md#outside-authors)) | Until the raise, ingest imports such an issue without the mark: still only proposed, but a triage policy may accept it. Roots imported before the raise are not marked. A reader below 49 stops at the raise. Formats 1 to 48 fold to the same state as before, pinned by their golden states |
| 50 | A merged `pr_status` may carry `merged_as`, the commit the request merged as (40 hex digits, only on `merged`), which ingest reads from GitHub. A merged root's provenance statement (`GET /v1/work/items/{item}/provenance`) names it as its subject ([work tracker](work-tracker.md#provenance)) | Until the raise, ingest records merges without the commit, and a statement for such a root names the last checked head instead. A reader below 50 stops at the raise. Formats 1 to 49 fold to the same state as before, pinned by their golden states |
| 51 | `contenders_set` has a fix root tried by 2 to 4 contender items, each pushing its own branch with no request, and opens a `select` review that waits on them; `selected` records the contender the root goes on from ([work tracker](work-tracker.md#best-of-n)) | Until the raise, both records are refused and a root is tried one way at a time. A reader below 51 stops at the raise. Formats 1 to 50 fold to the same state as before, pinned by their golden states |
| 52 | A spec `doc_read` may list `unshaped` sections, for a doc whose marker names `ears`, and a proof may be a `property` test. `spec_published` is refused with `unshaped` while the read lists any ([spec editor](design/spec-editor.md#requirement-shape)) | Until the raise, the tracker drops the list and keeps a property proof as a check, so a spec publishes as before. A read made before the raise lists no unshaped section, so its commit still publishes; the next read after a change is checked. A reader below 52 stops at the raise. Formats 1 to 51 fold to the same state as before, pinned by their golden states |
| 53 | A merged root may carry `deployed`, `rolled_back` and `reverted` records, from a person or ingest, and lane metrics count them ([deploys and reverts](work-tracker.md#deploys-and-reverts)) | Until the raise, the fold refuses the three records as `format`, so ingest and people write none. Roots merged before the raise can be given deploys and reverts afterwards; the counts go by when the root merged. A reader below 53 stops at the raise. Formats 1 to 52 fold to the same state as before, pinned by their golden states |
| 54 | `architecture_requested` opens an `architecture` item: ingest asks for a first draft of a repo with no `architecture/` and for a sweep when the head moved, a person for a review; `architecture_set` sets a repo's sweep interval or turns the station off ([architecture station](work-tracker.md#architecture-station)) | Until the raise, the fold refuses both records as `format` and ingest drops the refusal, so nothing opens; the first head that moves after the raise asks again. A reader below 54 stops at the raise. Formats 1 to 53 fold to the same state as before, pinned by their golden states |
| 55 | A root keeps how many times a person sent its request back for changes, and lane metrics count that with the other signals that a merge's [lane misjudged it](work-tracker.md#risk-lanes) | No new record. Until the raise, `changes_requested` keeps only the open ask as before, so a send-back before the raise does not count. A reader below 55 stops at the raise. Formats 1 to 54 fold to the same state as before, pinned by their golden states |
| 56 | `line_stopped`, `line_restarted` and `line_set` stop and restart a repo's line, and with `on_main_red` a red default branch stops it; claims of work that would push to a stopped repo wait ([stopping the line](work-tracker.md#stopping-the-line)) | Until the raise, the fold refuses all three as `format`, so no line is stopped and every claim is handed out as before. A reader below 56 stops at the raise. Formats 1 to 55 fold to the same state as before, pinned by their golden states |
| 57 | `auto_merge_set` turns a lane-based merge on for a repo whose lane gate is open; `auto_merge_started` records the tracker merging a due low-lane root; a revert, rollback or red default branch from an auto-merged root turns it off and stops the line ([auto-merge](work-tracker.md#auto-merge)) | Until the raise, the fold refuses both records as `format`, so nothing merges by its lane. A reader below 57 stops at the raise. Formats 1 to 56 fold to the same state as before, pinned by their golden states |
| 58 | `architecture_changed` puts each change to a repo's architecture files on the log with what changed, and the fold keeps a short history per repo with the roots merged since the change before ([architecture history](work-tracker.md#architecture-history)) | Until the raise, the fold refuses the record as `format`, and the tracker writes none, so the map keeps only the latest tree as before. The first read after the raise starts a repo's history from nothing. A reader below 58 stops at the raise. Formats 1 to 57 fold to the same state as before, pinned by their golden states |
| 59 | `architecture_changed` with `backfill` and `committed_ms`: a person sends a repo's architecture files at each commit of its git history with `kbl-tool arch history`, before ingest's first read ([backfill from git](work-tracker.md#backfill-from-git)) | Until the raise, the fold refuses a backfill as `format` and the route answers that the log needs 59; live changes go on as in 58. A reader below 59 stops at the raise. Formats 1 to 58 fold to the same state as before, pinned by their golden states |
| 60 | `incident` records an incident or alert from ingest or a person, `incident_attributed` names the merged roots a person confirms caused it, and `incident_settings_set` sets a repo's suspect window; an attributed root counts as an escaped defect in its lane and trips auto-merge ([incidents](work-tracker.md#incidents)) | Until the raise, the fold refuses all three as `format`, so no incident is kept and lane metrics count none escaped. A reader below 60 stops at the raise. Formats 1 to 59 fold to the same state as before, pinned by their golden states |
| 61 | `pr_architecture` records what a request does to the repo's structure on its head, `structure_approved` lets a person cover the links between components it adds, rulings and proposals may name `edges` a current ruling covers, and lane rules may name `elements`; a structural request is `high`, never `would_merge`, and not `merge_ready` until covered ([structural changes](work-tracker.md#structural-changes)) | Until the raise, the fold refuses both records, a ruling or proposal with `edges` and a `lanes_set` with `elements` as `format`, and lanes and `merge_ready` read as before. A reader below 61 stops at the raise. Formats 1 to 60 fold to the same state as before, pinned by their golden states |
| 62 | `architecture_drift` records, per outermost part, what `arch calls` finds the files leave out, each time the tracker holds a repo's architecture tree and call graph for the same commit and a count moved ([drift](architecture.md#drift)) | Until the raise, the fold refuses the record as `format` and the tracker writes none. A reader below 62 stops at the raise. Formats 1 to 61 fold to the same state as before, pinned by their golden states |
| 63 | `review_comments` records what people with write access said on an agent's request, a note may name its `file`, comments count toward the repo's [retro](work-tracker.md#retro) by group with their own threshold (`comments` on `retro_set`), and a retro may propose a review check | Until the raise, the fold refuses `review_comments`, a note with `file`, a `retro_set` with `comments` and a review-check proposal as `format`, and retros count as before. A reader below 63 stops at the raise. Formats 1 to 62 fold to the same state as before, pinned by their golden states |
| 64 | `fix_asked` and `main_fix_asked` let a person [have an agent fix](work-tracker.md#asking-for-a-fix) a failed check or a red default branch, and `check_failed` and `main_status` may name the [`jobs`](work-tracker.md#the-jobs-behind-a-failure) behind a red, which decide whether a failure is inherited and keep a red branch current | Until the raise, the fold refuses both new records and `jobs` as `format`, ingest sends failures without `jobs`, and failures are compared by the check's name. A reader below 64 stops at the raise. Formats 1 to 63 fold to the same state as before, pinned by their golden states |
| 65 | `done` may name workflow `runs` the item waits on, and ingest's `run_ended` says how each ended ([Waiting on workflow runs](work-tracker.md#waiting-on-workflow-runs)) | Until the raise, a `done` with `runs` and `run_ended` are refused as `format`. A reader below 65 stops at the raise. Formats 1 to 64 fold to the same state as before |
| 66 | `verification_set` lists, per repo, the lanes whose requests need CI to confirm their revert checks and mutation score before they are `merge_ready` ([verified tests](work-tracker.md#verified-tests)) | Until the raise, the fold refuses the record as `format` and `merge_ready` reads as before. A reader below 66 stops at the raise. Formats 1 to 65 fold as before, except that an attempt with a revert check also keeps the test it named (`revert_tests`) |

`org.events` ([teams](design.md#teams)) has its own number, `ORG_FORMAT` in `core/src/org.rs`, now 4. It follows the same rules. An org admin raises it with `POST /v1/org/records` and `{"record": {"kind": "format_raised", "to": 4}}`; a reader below the new format stops at the raise.

| Org format | Adds | What waits for the raise |
|---|---|---|
| 1 | Every org record before org formats | Nothing |
| 2 | `format_raised`, `connection_set` (a team's connection: vendor, worker group, budget pool and which of its sources it serves) and `budget_set` (a pool's calls per hour, the part kept back, the wake cap), and `GET /v1/ingest/config`, which answers a worker's connection and its pool's budget. Source leases and group membership are cache entries, not records, so they need no format ([Sources](design/sources.md)) | Until the raise, `connection_set` and `budget_set` are refused with `format`, and every worker's config answers `connection: null`, so ingest stays file-managed |
| 3 | The sources a team connects and their rules: `sources_connected`, `rules_template_set`, `rules_set`, `source_paused`, `source_resumed`, `source_removed`, `connection_rotated`, `connection_removed`, and a secret reference on `connection_set` ([Sources](design/sources.md)) | Until the raise, these records are refused with `format` |
| 4 | The decider grant ([feature spaces](design/feature-spaces.md#who-may-do-what)): `role_granted` with role `decider`, narrowed to some of a team's sources, and `role_revoked` with a `role`. It is held beside the member's role | Until the raise, a decider grant is refused with `format` and `POST /v1/teams/{team}/members` answers `409` |

The log has a format too. A `format_raised` record moves it up. Only a person
can write one.

## Rules for readers

A reader is anything that folds `work.events`: the tracker and the dashboard
page.

| The record | What the reader does |
|---|---|
| Format the build reads, known kind | Folds it |
| Format the build reads, with a field the build does not know | Folds it and ignores the field |
| Format the build reads, with a kind the build does not know | Skips it. Only logs from before formats can hold one: the tracker now refuses to log a kind it does not know |
| Not JSON, or `v` is not a whole number from 1 up | Skips it, with a line in the tracker's output |
| Format above what the build reads | **Stops.** The tracker does not serve. The page asks for a reload |

Stopping is the point of the last row. A reader that skipped a record it could
not read would fold a different state from the tracker that wrote it, and then
hand out work or show stages from that wrong state.

## Rules for writers

The tracker stamps each record with the lowest format whose readers fold it
the way this build does (`WorkRecord::format`). A record that uses nothing new
is still written as format 1, even by a much later build.

The fold refuses a record stamped above the log's format. So a new tracker
writes nothing an older one cannot read until a person raises the format.

A `format_raised` record is stamped with the format it raises to. A reader
that cannot read what follows therefore stops at the raise itself.

## Rules for changing the fold

Ask one question about a change to a record or to the fold: would a build
that does not have the change fold any log to a different state?

- **No.** Keep the format. The usual case is a new field the fold does not
  read, such as text that is only shown to people.
- **Yes.** Add 1 to `FORMAT`, and make `WorkRecord::format` return the new
  number for the new kind or for a record that uses the new field. A new kind
  is always a yes, and so is a new field the fold reads. Such a field is
  optional, and a record without it folds exactly as before.

The fold of an old log must never change. A build folds a format 1 record the
way the first build did, forever. The one exception is an item's reported
cost total, which saturates at the largest number where the first build
overflowed.

A new kind cannot be missed: `WorkRecord::format` names every kind, so the
build fails until the new one has a format, and `core/tests/format.rs` holds
the frozen list of format 1 kinds.

A new field is different. Nothing in the build can tell that the fold now
reads a field it did not read before. So this is a review rule: a pull
request that makes the fold read a new field of an existing kind must raise
`FORMAT` and return the new number from `WorkRecord::format` when the field
is set. Reviewers check it.

## The tracker's routes

Ingest and `kbl-mcp` call the tracker over REST. The rule is
the same one Felix uses on its wire: a new request field is optional and its
absence means the old behaviour, and a caller ignores reply fields it does not
know. The tracker is upgraded first, so a caller never asks for a route the
tracker does not have yet.

## How CI holds this

- **Old logs.** `core/tests/format.rs` reads logs written before formats
  existed and checks that they are format 1, are written back without `v`,
  and fold to the same state with or without `"v":1`. The stored states in `wasm/golden`
  did not change when formats were added.
- **Each later format.** `core/tests/work_format_2.jsonl` raises a log to
  format 2 and uses it, including a format 2 record before the raise, which
  the fold refuses. Its state is pinned in `wasm/golden/format_2.state.json`
  and folded by the core, the WebAssembly build and the page's tests.
  `core/tests/work_format_3.jsonl` and `wasm/golden/format_3.state.json` do
  the same for format 3. Format 4 adds no record, so
  `core/tests/work_format_4.jsonl` pins the fold rule instead: the same claim
  of a redo on a red item is refused before the raise and folds after it, and
  a retry after that claim is released folds too. A second item's redo goes
  red again after it pushed: its retry is refused until a new note is written.
  `core/tests/work_format_5.jsonl` does the same for format 5: a prerequisite
  on a merged item with no release is refused before the raise and folds after
  it, and a later `merged` ask on a link that waits for a release keeps it
  waiting.
  `core/tests/work_format_6.jsonl` does the same for format 6: `imported` on an
  accepted prerequisite is a duplicate before the raise, is refused for an
  acceptance from before the raise or by the tracker, and ties it after a
  person accepts again. `core/tests/work_format_7.jsonl` flags and unflags
  items, with a `flagged` before the raise that the fold refuses;
  `core/tests/work_replay.rs` checks each step and that older logs have no
  flagged item. `core/tests/work_format_10.jsonl` takes each card action, with
  one before the raise and one of each refusal; `work_replay.rs` checks each
  step and that every older log folds with nothing snoozed or parked.
  `core/tests/work_format_11.jsonl` does the same for the review actions and the
  summary mark, with a `review_requested` before the raise and each refusal.
  `core/tests/work_format_12.jsonl` does the same for the assignee records, with
  a `taken` before the raise and each refusal.
  `core/tests/work_format_16.jsonl` sets and lifts a block, and `format.rs`
  checks that a log raised only to 15 refuses it.
- **A run's own records.** `core/tests/run_format.rs` checks that every run
  log kind (the frozen `core/tests/run_log_format_1.jsonl`) and a task of the
  first format are written byte for byte as before formats, and that a newer one is refused, not skipped. `kbl-mcp`'s tests
  check that a worker hands back a task of a newer format without running or
  dead-lettering it, and that a result it cannot read still settles a
  redelivered task.
- **The replay corpus** ([#117](https://github.com/GetFelix/KBL/issues/117))
  will keep a log from every release with its folded state. Each record in a
  stored log carries the format its release wrote, so the corpus pins every
  format ever shipped: CI folds each log with the current core and compares.
  A log that holds a `format_raised` pins the raise as well.
- **Old and new builds on one log.** `dev/check-upgrade.mjs` runs the previous
  tracker build and the new one in turn over the same `work.events`, forward,
  back and forward again, with agents on the previous `kbl-mcp`. Claims
  survive each switch and each item is claimed and done once. The run never
  raises the format, so both builds write format 1 only and this run does not
  show a reader stopping at a newer format; the unit tests of `core`, the
  tracker and the page do. "Previous" is
  the commit a change is based on until KBL has releases; then it is the
  last release.

  A deliberate break during development, such as a rename of something both
  builds must agree on, can be declared with a line starting `Upgrade-Break:`
  in the message of any commit between the previous build and this one. The CI
  step then prints that line and skips this check; it never skips for a
  change that has not declared one.

### Changing a golden on purpose

`wasm/golden` holds a log from every format (`format_2` up to the current one),
the logs written before formats existed, and the state the fold gave each. The
core and the page fold every log and compare, so a fold change that alters an
old log's result fails `cargo test` and the page's tests. A fold change should
not do that (see "Rules for changing the fold"), so the usual fix is the code.

When the new result is the intent, such as a new format's own log:

1. Regenerate with `WRITE_GOLDEN=1 cargo test -p kbl-wasm --test golden` and
   read the diff of every `.state.json`.
2. Add a fragment under `changelog.d/` that names each changed file by its stem
   (`format_3`) and says why the result moved.

The `lint` job runs `node scripts/check-golden.mjs`, which fails a pull request
that touches `wasm/golden` without such a fragment. A new `core/tests/work_*.jsonl`
log must also be listed in `wasm/tests/golden.rs`, and every format needs its
own log; a test fails otherwise.

## A run's own records

A run has records of its own beside `work.events`: its run log, its tasks
and the values in its caches. All of a run's programs are started together,
so two builds rarely meet inside one run. The rules below are for when they
do.

**Run log** (`agents.log.<run>`). Each record has a format in `v`, with the
same rules as `work.events`: no `v` means format 1, format 1 is frozen and
written without `v`, and `Record::format` in `core/src/record.rs` names a
format for every kind. A new field of an existing kind, or a new shape
inside a field, is a review rule as it is for the fold. `RUN_LOG_FORMAT` is 1 today. A reader that builds
anything from a run log reads it with `record::read` and stops at a record of
a newer format. Nothing decides from a run log today: `kbl-tool run log`
prints the records as they are, whatever their format.

**Tasks** (`agents.tasks.<run>`). A task has a format in `v` as well
(`TASK_FORMAT` in `core/src/task.rs`, 1 today, left out at 1). A worker runs
what a task says, so a worker that got a task of a newer format would run it
without the part it cannot read. Instead `task_claim` hands the task back,
logs a `refused` record and tells the agent to upgrade. The task is not
dead-lettered, so a newer worker can still take it. Handing it back uses up
one of the task's deliveries, and workers give up on a task after two. So
when a release raises the task format, upgrade every `kbl-mcp` of a run
before its planner posts with the new one. A `kbl-mcp` from before task
formats does not know `v` at all: it runs a newer task as if it were format
1 and hands nothing back, so none may be left in a run by then. A worker
that only reads format 1 also hands back a newer task that already has a
result, until Felix dead-letters it; nothing is lost, the log just shows the
refusals.

**Cache values** (results, leases, presence, the board) have no format, and
do not need one, because nothing is decided from what a value holds:

| Value | What is decided, and from what |
|---|---|
| A task's result | Whether the task is finished: from the key being there. The first write wins in Felix. A worker that cannot read the value still settles a redelivered copy; it only leaves out the `task_duplicate` record |
| A lease | Who holds it: from the cache version, which is the fencing token. The value is the holder's name, for people to read |
| Presence | Whether an agent is up: from the key and its TTL. The value is shown, not acted on |
| The board | Nothing. The text goes to a model |

Only a task's result has a reader today (`kbl-mcp`); no program reads a
lease, presence or board value back. A reader ignores a field it does not
know in these values. A change that
would make a reader decide from a value's content gives that value a format
first.

## Derived streams

The ready streams are derived from `work.events`: a tracker publishes every
ready item again when it starts, and drops a ready record it cannot read.
