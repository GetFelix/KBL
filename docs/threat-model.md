# Threat model

Who can reach KBL (Kanban By Log, pronounced Kibble), what they could damage, and the check that stops each
attempt. Every tracker route, ingest route, MCP tool and record kind has a row.

A pull request that adds a route, a tool or a record kind adds its row here.
`scripts/check-threat-model.mjs` fails CI when one is missing. It finds routes
and tools in every crate of the workspace, and a path served with more than one
method needs a row per method, named like `` `PUT /v1/x` ``.

Each citation below names code as `file#symbol`: a function, constant or type,
written `Type::method` when the file declares the name more than once. Lines
change with every merge, so none are cited. `docs/threat-model-citations.json`
lists, per symbol, the exact lines the row relies on, and the check fails when
the symbol is gone or ambiguous, or no longer holds one of them. A new citation
fails until you add its entry there: pin the line that does the check, not a
closing brace near it.

A cell marked **None** is a gap with an open issue. The gaps are listed at
the end.

## Actors

| Actor | What it is | Credential | Trust |
|---|---|---|---|
| Person | Someone using the dashboard or the REST API | A person token from the tracker's token file, or a short-lived token the tracker issues after single sign-on ([Sign-in routes](#sign-in-routes)) | Trusted. Every person token can do everything a person can ([#120](https://github.com/GetFelix/KBL/issues/120)) |
| Agent | A model acting through `kbl-mcp` | An agent token for the tracker, and a Felix token for its run | Not trusted. Assume it follows any instruction it reads in an issue, a comment or a file |
| Ingest | The `kbl-ingest` worker that mirrors GitHub, GitLab, Azure DevOps or Jira | An ingest token, and a GitHub, GitLab, Azure DevOps or Jira credential | Trusted code that carries untrusted text |
| Gateway reader | A browser reading through felix-gateway | A gateway session scoped to one run | Read only (`dev/scope.toml`) |
| Webhook sender | Whoever posts to ingest's `/webhook` | The shared webhook secret | Not trusted without a valid signature |

Two more parties are outside KBL and can still steer it:

- **Anyone who can file or edit an issue or comment** in a repo an intake rule
  admits. Their text reaches agents as context.
- **Anyone who can push to an agent's branch or administer the repo.** They can
  make checks fail or add approvals. This is GitHub's own trust; the tracker
  never merges.

## Assets

| Asset | Where it lives | What an attacker wants |
|---|---|---|
| The log | `work.events` in Felix | Records that did not happen, or records under another name |
| Budgets | Folded from the log, per root | Free work, or more items, depth and redos than allowed |
| Holds | Folded from the log, plus the tracker's delivery table | To write on work it does not hold, or to keep work from others |
| Merges | GitHub. KBL records them and never merges | An item closed as merged that was not, or a merge into the wrong branch |
| Rules | `rules_set` records, shown in every claim reply | Instructions injected into every other agent |
| Artifacts | The artifacts cache, keyed by content hash | Other bytes shown under a trusted id |
| Credentials | The token file, the webhook secret, the GitHub credential (a token, or a GitHub App's private key, which ingest trades for short-lived installation tokens), the Jira credential (an API token or an OAuth access token), the Azure DevOps credential (a personal access token, or an Entra service principal's client secret and the access token it yields), the GitLab credential (a group or project access token), Felix tokens | Any of them |

## Trust boundaries

1. **Agent to tracker.** The bearer token names the caller
   (`tracker/src/http.rs#from_request_parts`). The name and role on a record come from the
   token, never from the body (`tracker/src/tracker.rs#finish`). The attempt
   number comes from the hold, never from the body
   (`tracker/src/tracker/tools.rs#held`, `tracker/src/tracker.rs#finish`).
2. **Tracker to log.** The tracker is the only writer of `work.events`. It
   appends a record only if the fold accepts it
   (`tracker/src/tracker.rs#append_expecting`), so every rule in
   `core/src/work_fold.rs` is a check on every route. A writer lease keeps a
   second tracker from writing (`tracker/src/tracker.rs#append_expecting`), and every
   append is conditional on the offset it expects, so a tracker that lost the
   lease cannot append after the new holder's records. After a refusal, or a
   write whose answer was lost, it reads the log again and writes again only
   once Felix grants it the lease after that read. Residual: a stale holder's
   write still lands if the new holder has written nothing since. The
   new holder's next write is then refused and it reads the stale record
   before writing, so the record is not lost, but it takes effect without the
   lease: a revoke or release written that way counts, late.
3. **Ingest to tracker.** A separate token and a short list of record kinds,
   only on roots ingest imported (`tracker/src/tracker/ingest.rs#allowed`,
   `tracker/src/tracker/ingest.rs#ingest_record_checked`).
4. **GitHub to ingest.** Issue text is data. The pull request an item reports
   is named by an agent, so ingest ties it to the item before it reads it
   (see [What ingest believes](#what-ingest-believes)).
5. **Agent to Felix.** `kbl-mcp` runs beside the model with the agent's
   Felix token. Nothing in `kbl-mcp` is a security check: an agent with its
   token and a raw client skips it. Felix grants are the check.

`kbl-mcp` takes its Felix token from `KBL_FELIX_TOKEN`, or renews one from an
ID token it reads from a file or a command (`mcp/src/credential.rs`). Both come
from the environment or a file, never a flag, so nothing shows in the process
list. The ID token file must be mode 600 or 400 (`mcp/src/credential.rs#read_file`).
The ID token is sent only to an `https` control plane, or `http` on this
machine (`mcp/src/credential.rs#exchange_url`), and the request does not
follow redirects (`mcp/src/credential.rs#http_client`). Errors name the step and the status, never a
token, the control plane's reply or the command line, and the command's stderr
is dropped. The ID token is the standing secret here: whoever reads the file or
runs the command can mint Felix tokens until the ID token expires or is revoked,
so give an agent one narrowed to its own run, not the administrator's. A
failed renewal keeps the current Felix token until it expires. Revoking the ID token stops renewals, not the Felix token in hand, and a stream already open outlives its
token's expiry (Felix `docs/auth.md`), so cut an agent off by revoking its Felix principal, not only the ID token.
6. **Browser to gateway.** Read only, one run.

When ingest signs in as a GitHub App, the private key is the standing secret:
anyone who reads the key file can mint installation tokens until the key is
revoked in GitHub. Keep it mode 600 or 400; ingest refuses to start with a looser key file. The key, the
signed JWT and the installation token are held in memory, never logged, and
left out of errors (GitHub's error text goes through the redactor first). An
installation token lives an hour and is replaced five minutes early, so a
leaked one is short-lived; the key is not.

When ingest signs in to Jira, the API token or OAuth access token is read from
an environment variable or a file for each request (`ingest/src/jira/transport.rs#Secret`) and
sent only as that request's `Authorization` header. It is not in the config,
the saved state, any record or any log line. Jira text is untrusted like
GitHub's: a filter that matches an issue says only that the issue is in scope,
never that its text is safe. Ingest writes to Jira only what its rule asks for
(a comment, a remote link, a workflow transition), only on an issue it
imported, and only for a pull request in a repository the rule maps issues to
(`ingest/src/sync.rs#announce`). That pull request is the agent's claim: a Jira
worker does not read pull requests, so only the repository is checked, not that
the pull request exists or is ours, and the link and comment on the issue say
what the agent named. An issue whose component maps to no repository
is imported but stays in Needs you (`ingest/src/sync.rs#park_unmapped`), so no
agent is handed work with no repository to run in.

When ingest signs in to Azure DevOps, the personal access token or the Entra
client secret is read from an environment variable or a file each time it is
used (`ingest/src/ado/transport.rs#Secret`) and sent only as that request's
`Authorization` header, or to the Entra token endpoint. The access token Entra
returns is held in memory until two minutes before it expires. None of them is
in the config, the saved state, any record, any error or any log line: an
Entra refusal reports only its status and error code, not the provider's
description (`ingest/src/ado/transport.rs#token`). New Azure DevOps OAuth app
registrations are deprecated, so there is no OAuth path. The credential needs
Work Items (Read), and Read & write only when a rule writes back; the adapter
refuses every write when no rule asks for one, so a worker given a read-only
credential cannot be steered into writing (`ingest/src/ado.rs#write_back`). A
service principal has no scopes, so its rights are whatever the organization
granted it, which the operator should keep to the projects the rules read.
Writes go only to a work item ingest imported (the engine writes back only for
its imported roots, `ingest/src/sync.rs#announce`) and only in a project a rule
reads (`ingest/src/ado.rs#project_of`). Work item text is untrusted like
GitHub's and is never put into a query or an address: queries are built from the
configured project, a date that is checked, and ids; a saved query is named by the
configuration and its path may not climb out of the queries tree
(`ingest/src/ado.rs#wiql_date`, `ingest/src/ado.rs#wiql_instant`,
`ingest/src/config.rs#check_ado`). Text written to a
work item is HTML-escaped (`ingest/src/ado.rs#html_escape`). A work item whose
area path maps to no repository is imported but stays in Needs you
(`ingest/src/sync.rs#park_unmapped`). A bad personal access token is answered
203 with a sign-in page, not a 401; the adapter reads it, and a redirect, as a
refusal so the project stalls and nothing is imported from the page
(`ingest/src/ado.rs#call`).

When ingest signs in to GitLab, the group or project access token (a bot user)
is read from an environment variable or a file for each request
(`ingest/src/ado/transport.rs#Secret`) and sent only as that request's
`PRIVATE-TOKEN` header, marked sensitive
(`ingest/src/gitlab/transport.rs#send`). It is not in the config, the saved
state, any record, any error or any log line: an error carries a status and
never GitLab's answer (`ingest/src/gitlab.rs#call`). Redirects are never
followed, so a token cannot be carried to another host, and one is read as a
refusal. The instance address comes from the config alone and must be https,
or http on loopback; an address with a user name, password, query or fragment
is refused at startup (`ingest/src/gitlab.rs#base_url`,
`ingest/src/config.rs#check_gitlab`). A page of a listing is
asked for by number, never by following a link the server sends, and no
address or query is built from issue text, so an issue cannot steer a request
(SSRF through the configured address is the operator's choice, and through
item text is not possible). The token needs `read_api`, and `api` only when a
rule writes back; the adapter refuses every write, including drafting a merge
request, when no rule asks for one
(`ingest/src/gitlab.rs#write_back`). Writes go only to a project a rule reads
(`ingest/src/gitlab.rs#project_of`), only for an issue ingest imported
(`ingest/src/sync.rs#announce`), and only as a comment, a `close` or `reopen`,
or a draft title on a merge request our own login opened. GitLab sends no
word of who merged beyond the merge request: a merge counts only into the
project's default branch, and only when GitLab names a merger who is not one
of our logins, so a merge whose merger or default branch cannot be read counts
nothing (`ingest/src/gitlab.rs#pull_request`). A system note and an internal
note are not imported as comments (`ingest/src/gitlab.rs#parse_note`).

`kbl-ingest check` writes nothing upstream. Its connection to the source refuses
every request that is not a GET (`ingest/src/check.rs#ReadOnly::send`). Azure DevOps
reads work items with a query that is a POST, so its guard lets through one
request and no other: a POST to `.../_apis/wit/wiql` whose body is a lone `SELECT`
query, which the service cannot turn into a write
(`ingest/src/check.rs#ReadOnlyWiql::send`, `ingest/src/check.rs#is_wiql_query`). Error text from a failed probe is run
through the secret redactor and never carries a response body
(`ingest/src/check.rs#safe`).

The token file must be mode 600 or 400 (`tracker/src/config.rs#load`), a token
may be listed once (`tracker/src/config.rs#parse`), and the lookup takes the
same time for a wrong token as for a right one (`tracker/src/config.rs#entries`).
The tracker and the webhook serve plain HTTP, so each refuses to listen on
an address other than loopback unless a flag says a TLS proxy is in front
(`tracker/src/main.rs#check_listen`, `ingest/src/main.rs#check_listen`). The flag is a promise
the process cannot check: set it without a proxy and tokens cross the network
in the clear. Callers are not checked either: `kbl-mcp` and ingest send their
token to whatever tracker URL they are given, `http://` included. Tokens are long-lived ([#121](https://github.com/GetFelix/KBL/issues/121)).
There is no request rate limit; a refused call writes nothing, and the first
cap an attempt hits is logged once (`tracker/src/tracker/tools.rs#note_refusal`).

The snapshot folder (`KBL_TRACKER_SNAPSHOT_DIR`, off by default) holds a copy of
each team's folded state, so whoever can write to it can change what the tracker
believes at the next start. It is created mode 700 and is trusted like the token
file. A file is used only if a digest over its body matches, its fold revision is
the build's, and a hash over every record it covers still matches `work.events`
(`tracker/src/tracker/snapshots.rs#restore`); the hash does not cover the state
inside the file, so the digest stops damage and not a deliberate edit. A file that
fails is removed and the next one is tried, then a full fold. A file is written
to a temp file, synced, renamed and the folder synced
(`tracker/src/tracker/snapshots.rs#write`), so a crash leaves the old one.

## Tracker routes

Every route but `/healthz` needs a bearer token. A wrong kind of token gets
403. Request bodies are limited to 2 MB by the HTTP layer.

### Request keys

Every agent and person write route but the calls that end a claim takes an
optional `request_key` ([the API](work-tracker.md#request-keys)). It is
chosen by the caller, so the caller controls the key and nothing else.

| Attack | Check |
|---|---|
| Use a key to read what another caller wrote, or to stop their write | Keys are kept per caller and kind of caller, so another caller's key finds nothing (`tracker/src/tracker/request_keys.rs#keyed`) |
| Reuse a key with another body to slip a different write past a check, or get the first write's answer for it | The digest of the route and body must match, or the call is `409` `request_key_reused` and writes nothing (`tracker/src/tracker/request_keys.rs#keyed`) |
| Replay a write the agent may no longer make, such as after losing its claim | A replay writes nothing and answers only with the caller's own first record: its kind, item and offset. The token is checked first |
| Fill the tracker's memory with keys | The last 256 keys of each caller are kept (`tracker/src/tracker/request_keys.rs#remember`); a key is also bounded as a name |
| Send the same key twice at once to write twice | A key whose write is running is refused (`tracker/src/tracker/request_keys.rs#take`) |

### Agent routes

All of them need an agent token (`tracker/src/http.rs#agent`).

| Route | Fields the agent controls | What they could steer | Check |
|---|---|---|---|
| `/v1/work/next` | `wait_seconds`, `review_tiers`, `kinds`, `tiers`, `repo`, `exclude_roots` | Hold a connection open; claim work it should not | Wait capped at 30 s (`tracker/src/tracker.rs#claim_loop`). A claim needs a Ready item, tries left and cost left (`core/src/work_fold.rs#step_record`). Any agent may claim any Ready item ([#120](https://github.com/GetFelix/KBL/issues/120)) except one assigned to another agent: the fold refuses that claim as `not_assignee` (`core/src/work_fold.rs#step_record`), and the tracker never publishes such an item to a lane, hands it only to its assignee (`tracker/src/tracker.rs#try_assigned`), and acks a ready record of it that another agent polls, without a nack or a new publish (`tracker/src/tracker.rs#claim_from`), so no agent loops on it or spends Felix's handouts. An agent assignee that is revoked or calls nothing for `KBL_ASSIGNEE_AWAY_SECS` is dropped by the sweep (`tracker/src/tracker.rs#drop_away_assignees`). `review_tiers`: a review is given only to an agent that names its tier; at most 4 names, an unconfigured one is refused (`tracker/src/tracker.rs#review_lanes`). An agent that worked a tree is skipped for its reviews (`tracker/src/tracker.rs#try_claim`, `tracker/src/tracker.rs#try_claim`) and the fold refuses the claim too (`core/src/work_fold.rs#step_record`). A held claim is handed back, or extended, only while the log's tip still shows the hold (`tracker/src/tracker.rs#hold_at_tip`). Filters only narrow: a filtered or turn-taking claim is chosen from the same candidates a plain claim may take (`tracker/src/tracker/selection.rs#candidates`), skips another agent's assignee items, reviews of the agent's own work and unnamed review lanes, and goes through the same fold and tail check (`tracker/src/tracker.rs#direct_claim`); no ready record is polled for an item that was passed over. Unknown kinds or tiers and more than 64 excluded roots are refused (`tracker/src/tracker/selection.rs#parse`) |
| `/v1/work/peek` | `limit` (clamped to 50), `review_tiers`, `kinds`, `tiers`, `repo`, `exclude_roots` | Learn more than the caller may claim; use it to wear the tracker down | Agent token only. It lists items the caller could claim and nothing else, from the state in memory: no write, no ready record polled (`tracker/src/tracker/selection.rs#peek`). An item assigned to another agent is not listed |
| `/v1/work/extend` | `item` | Keep another agent's claim alive, or its own after losing it | Must own the delivery and the hold (`tracker/src/tracker.rs#holding`, `tracker/src/tracker.rs#holding`) |
| `/v1/work/complete` | `item`, `claim`, `attempt`, `usage` | Finish work it does not hold; finish over open children; report no usage, or a model with no price; claim a replay of an outcome it did not write | `claim` (or `attempt`) only replays a record this agent wrote, of the same kind, ending that claim (by attempt, its own latest claim of it); a lapse the tracker wrote stays `lost`, and a `claim` or `attempt` that is not the one held ends nothing (`tracker/src/tracker.rs#ended_by`, `tracker/src/tracker.rs#finish`). Holder only (`tracker/src/tracker.rs#finish`, `core/src/work_fold.rs#step_record`). Open children refuse it (`core/src/work_fold.rs#step_record`). A fix is not closed by `done`; a merge or a person closes it. Usage: what each model used is the agent's word; the fold prices it and charges at least the floor the tracker writes on the record, `KBL_COST_FLOOR_MICROS` (`core/src/work_fold.rs#charge`). At most 16 entries, one per model, plain model names; a `cost_micros` is refused (`core/src/work_fold.rs#check_charge`, `tracker/src/http.rs#usage_of`); the item total saturates (`core/src/work_fold.rs#charge`) |
| `/v1/work/release` | `item`, `claim`, `attempt`, `reason`, `why`, `usage` | Release another's work; write a huge record; dodge the two tries by calling a failure a wait; take back an item another agent claimed after a lapse | `claim` and `attempt` replay only as for `complete`. Holder only (`core/src/work_fold.rs#step_record`), except that from format 14 the agent whose hold lapsed may release as a wait once, while nobody has claimed since (`core/src/work_fold.rs#late_writer`, `tracker/src/tracker.rs#lapsed_attempt`); a claim clears that window (`core/src/work_fold.rs#step_record`). A wait gives the claim back (`core/src/work_fold.rs#park_wait`) but flags the item into Needs you, so only a person sends it out again; a late failure is refused (`tracker/src/tracker.rs#release`). Two claims per attempt (`core/src/work_fold.rs#step_record`). `reason` is held to 4 KiB (`tracker/src/tracker/tools.rs#check_sizes`). Usage: what each model used is the agent's word; the fold prices it and charges at least the floor the tracker writes on the record, `KBL_COST_FLOOR_MICROS` (`core/src/work_fold.rs#charge`). At most 16 entries, one per model, plain model names; a `cost_micros` is refused (`core/src/work_fold.rs#check_charge`, `tracker/src/http.rs#usage_of`) |
| `/v1/work/give_up` | `item`, `claim`, `attempt`, `reason`, `usage` | Same as release | `claim` and `attempt` replay only as for `complete`. Holder only (`core/src/work_fold.rs#step_record`). `reason` is held to 4 KiB (`tracker/src/tracker/tools.rs#check_sizes`). Usage: what each model used is the agent's word; the fold prices it and charges at least the floor the tracker writes on the record, `KBL_COST_FLOOR_MICROS` (`core/src/work_fold.rs#charge`). At most 16 entries, one per model, plain model names; a `cost_micros` is refused (`core/src/work_fold.rs#check_charge`, `tracker/src/http.rs#usage_of`) |
| `/v1/work/post` (child or proposal) | `item`, `key`, `work`, `title` | Create work outside its tree, flood Triage with proposals, or create a kind it may not | Must hold `item` (`tracker/src/tracker/tools.rs#post`). Only split, augment, question, test or a proposal (`tracker/src/tracker/tools.rs#parse`). Children draw from the root's items and depth (`core/src/work_fold.rs#propose`). 24 posts per attempt (`core/src/work_fold.rs#propose`). A proposal waits for a person; an agent may have 16 waiting at once and 8 from one root, over all its attempts, and a decision frees a slot. The tracker checks this before it appends (`proposal_room`, `tracker/src/tracker/tools.rs`), so the fold of an old log does not change. Proposals draw no budget and a key can be reused across claims ([#109](https://github.com/GetFelix/KBL/issues/109)) |
| `/v1/work/post` (`work: "prerequisite"`) | `target_source`, `target_repo`, `title`, `why`, `evidence`, `existing`, `done_when`, `claim`, `attempt`, `usage` | File work in another repo's Triage, without limit; link to another tree | `claim` and `attempt` replay only as for `complete` (`tracker/src/tracker/tools.rs#prerequisite`). Only a source and repo in the agent's grants or those of its own tree; a grant names both (`tracker/src/config.rs`), and a missing item answers the same as a hidden one (`tracker/src/tracker/tools.rs#prerequisite`). Holder, no cycle (`core/src/work_fold.rs#prerequisite`), not closed (`core/src/work_fold.rs#prerequisite`). From format 5, `done_when: released` may name an item closed as merged or completed with no release yet (`core/src/work_fold.rs#prerequisite`). A new one counts against the same pending-proposal caps as `proposal`. Sizes (`tracker/src/tracker/tools.rs#prerequisite`). Evidence target: a `work.events` record of the same tree, or the record its context entry says made the item; another stream is refused (`tracker/src/tracker.rs#evidence_in_tree`). Usage: what each model used is the agent's word; the fold prices it and charges at least the floor the tracker writes on the record, `KBL_COST_FLOOR_MICROS` (`core/src/work_fold.rs#charge`). At most 16 entries, one per model, plain model names; a `cost_micros` is refused (`core/src/work_fold.rs#check_charge`, `tracker/src/http.rs#usage_of`). `title` and `why` are read by a person before accepting. From a held triage item the same checks apply, except that nothing is charged and `usage` sent is not recorded (triage reports it when it completes), and the item under triage waits instead (`tracker/src/tracker/tools.rs#prerequisite`): the agent can hold up the item it triages, as it can with `unclear`, until a person removes the link |
| `/v1/work/link` | `item`, `to` | Link across trees; block work it does not hold | Same tree only (`core/src/work_fold.rs#agent_may_link`). Must hold `item`, a child of it or its parent (`core/src/work_fold.rs#agent_may_link`). No cycle (`core/src/work_fold.rs#step_record`). 100 links per attempt (`core/src/work_fold.rs#step_record`). A repeat is refused (`tracker/src/tracker/tools.rs#link`) |
| `/v1/work/context` | `item` | Read context of work it does not hold | Must hold the item or its parent (`tracker/src/tracker/tools.rs#context_read`) |
| `/v1/work/context/add` | `item`, `entry`, `text` | Write on work it does not hold; replace what ingest or a person wrote | Must hold the item or a child of it (`core/src/work_fold.rs#step_record`). Text inline up to 4 KiB (`tracker/src/tracker/tools.rs#check_sizes`). 100 writes per attempt (`core/src/work_fold.rs#step_record`). An agent replaces only an entry it wrote itself; ingest's, a person's and the fold's stay, refused as `not_your_entry` before the record is logged (`tracker/src/tracker/tools.rs#context_add`). From format 6 the `prerequisite` entry is refused to agents even where none exists. The fold takes such a record from an old log as it always did. A `files` entry puts an overlap warning, and a suggestion that one item wait on another, on the other items' cards in the same repo (`core/src/overlap.rs`). It is only a suggestion: nothing links or blocks until a person records a `linked`. The record names the agent in `by`, and the fold keeps it per entry in `context_agents` |
| `/v1/work/progress` | `note`, `branch`, `pr` | Point the item at someone else's pull request so its merge or checks count | Holder only (`core/src/work_fold.rs#step_record`). One request, one open item (`core/src/work_fold.rs#step_record`). Sizes (`tracker/src/tracker/tools.rs#check_sizes`). 100 per attempt (`core/src/work_fold.rs#step_record`). `pr` is only a name: see [What ingest believes](#what-ingest-believes) |
| `/v1/work/decide` | `phase`, `so_far`, `question`, `options`, `chosen`, `why`, `commit`, `evidence`, `revert_check` | Fill the log; cite evidence that is not there; claim a test guards a fix | Holder only (`core/src/work_fold.rs#step_record`). Sizes and counts (`tracker/src/tracker/tools.rs#progress`, `tracker/src/tracker/tools.rs#decide`). 200 per attempt (`core/src/work_fold.rs#step_record`). Evidence is before the record (`core/src/work_fold.rs#step_record`). Test name 400 bytes (`core/src/work_fold.rs#step_record`). A revert check is the agent's word; only one that failed without and passed with the fix is listed as proven. Evidence target: a `work.events` record of the same tree, or the record its context entry says made the item; another stream is refused (`tracker/src/tracker.rs#evidence_in_tree`) |
| `/v1/work/finding` | `item`, `severity`, `file`, `line`, `title`, `scenario`, `verdict` | Fill the log; make fix work without limit; write on a review it does not hold or for an older request | Holder of a review item only (`core/src/work_fold.rs#finding`, `core/src/work_fold.rs#review_of`). Sizes: file 400, title 200, scenario 4096 bytes, line from 1 (`tracker/src/tracker/tools.rs#check_sizes`, `core/src/work_fold.rs#finding`). 40 per attempt (`core/src/work_fold.rs#finding`). The request must still be the root's (`core/src/work_fold.rs#finding`). A `fix` draws one item from the root's budget; a `defer` is a proposal a person accepts and counts toward the same pending-proposal caps as `proposal` |
| `/v1/work/verdict` | `item`, `verdict`, `why` | Recommend a merge with fixes open; give a verdict from a first pass; skip the verdict | Holder of a final review only (`core/src/work_fold.rs#step_record`, `core/src/work_fold.rs#step_record`). `why` at most 2048 bytes (`tracker/src/tracker/tools.rs#check_sizes`). `merge` is refused while a fix a review asked for is open (`core/src/work_fold.rs#step_record`). A final review cannot finish without one (`core/src/work_fold.rs#step_record`). It is advice: nothing here merges or closes |
| `/v1/work/triage` | `item`, `tier`, `why`, `duplicate_of`, `unclear`, `depends_on`, `related`, `split` | Triage an item it holds no triage for; raise its own work's tier; park an item in Needs you; point a duplicate at nothing; fill the log | Holder of the triage item only, and the record names that item's parent, never an item the agent picks (`tracker/src/tracker/tools.rs#triage`, `core/src/work_fold.rs#may_triage`). It is a proposal: a tier a person set stands (`core/src/work_fold.rs#step_record`). `why` at most 4096 bytes (`tracker/src/tracker/tools.rs#triage`). `duplicate_of` must be another item the agent can see; a missing item and one outside its grants get the same refusal (`tracker/src/tracker/tools.rs#triage`). `depends_on` follows the same rule, and may not name the item itself or repeat; `related` follows it too and may not also be in `depends_on`, and naming one is refused as `needs_format_18` below format 18 (`tracker/src/tracker/tools.rs#triage`); `depends_on`, `related` and `split` hold at most 8 entries and a split title at most 256 bytes (`triage_lists`, `tracker/src/tracker/tools.rs#triage_lists`). None links, relates or creates anything: a person acts on them. A tier never changes the tier an admitted root has. `unclear` only sends the item to a person as a question. The same answer again from the same holder is not logged; an attempt logs at most 4 different answers, then the call is refused; a new holder of the same attempt shares the count (`triage_full`, `core/src/work_fold.rs`) |
| `/v1/work/step` | `command`, `exit_code`, `output` | Claim a command passed | Holder only (`core/src/work_fold.rs#step_record`). Sizes (`tracker/src/tracker/tools.rs#check_sizes`). 500 per attempt (`core/src/work_fold.rs#step_record`). A step is the agent's word. Check results come from ingest, never from steps |
| `/v1/work/edit` | `file`, `hunk`, `decision` | Tie an edit to another attempt's decision | Holder only (`core/src/work_fold.rs#step_record`). The decision is one of this attempt's (`core/src/work_fold.rs#step_record`). Sizes (`tracker/src/tracker/tools.rs#check_sizes`). 500 per attempt (`core/src/work_fold.rs#step_record`) |
| `/v1/work/ask` | `text`, `options`, `default`, `usage` | Flood Needs you; report no cost; loop an item without a person by asking | Holder only, or from format 14 the agent whose hold lapsed, once (`core/src/work_fold.rs#step_record`, `core/src/work_fold.rs#late_writer`). From 14 the ask ends the hold and gives the claim back (`core/src/work_fold.rs#park_wait`); the item stays in Needs you until a person answers. At most 8 options of 200 bytes (`tracker/src/tracker/tools.rs#check_options`). 20 per attempt (`core/src/work_fold.rs#step_record`). Usage: what each model used is the agent's word; the fold prices it and charges at least the floor the tracker writes on the record, `KBL_COST_FLOOR_MICROS` (`core/src/work_fold.rs#charge`). At most 16 entries, one per model, plain model names; a `cost_micros` is refused (`core/src/work_fold.rs#check_charge`, `tracker/src/http.rs#usage_of`); the item total saturates (`core/src/work_fold.rs#charge`) |
| `/v1/work/answer` | `item`, `question`, `text`, `chosen`, `evidence`, `moves_to` | Answer a question nobody asked it; move work to another repo | `moves_to` is refused (`tracker/src/http.rs#answer`) and the fold refuses it from an agent (`core/src/work_fold.rs#check_then`). Must hold a question item under `item` (`core/src/work_fold.rs#may_answer`). Only the open question (`core/src/work_fold.rs#step_record`). `chosen` is one of the options (`core/src/work_fold.rs#step_record`). 10 per attempt (`core/src/work_fold.rs#step_record`). The resume item obeys the depth limit (`core/src/work_fold.rs#check_then`). Evidence target: a `work.events` record of the same tree, or the record its context entry says made the item; another stream is refused (`tracker/src/tracker.rs#evidence_in_tree`) |
| `/v1/work/rules/read` | `item` | Read rules of work it does not hold | Holder only (`tracker/src/tracker/tools.rs#rules_read`) |
| `/v1/work/rulings` | `item`, `ack` | Read a feature's rulings through an item it does not hold; claim to have read a set it did not, to hide that its work is behind | Agent token only: a person's or ingest's gets 403. The agent must hold the item, and the item must be under a feature (`not_under_a_feature`), so it reads only the set above work it was handed (`tracker/src/tracker/features.rs#Tracker::rulings_read`). `ack` writes `rulings_seen` for the version the tracker just read, never one the body names. The rulings are text a decider committed and the tracker redacted, so reading adds no new secret. The claim reply carries the same block (`tracker/src/tracker/features.rs#feature_block`) |
| `/v1/work/rulings/propose` | `item`, `title`, `text` | Pass a person's proposal off as an agent's, or an agent's as another's; propose on a feature the agent works nowhere under; flood the deciders' queue; commit, accept or reject by proposing | Agent token only: a person's (an org admin's too), ingest's or none gets 403 or 401, and the body takes no agent name, so an unknown field is a 422. The agent must hold the item and the item must be under a feature (`not_under_a_feature`); the source on the proposal is the token's agent, the held item and the attempt, read from the claim under the write lock (`tracker/src/tracker/features.rs#Tracker::agent_feature_note`), and the fold checks the same against the hold again (`core/src/work_fold/feature.rs#State::check_source`). Writes `ruling_proposed` and nothing else: no ruling, no accept, no reject, and the ruling set's version does not move. At most 3 open per agent, 30 open from all agents and 20 ever from one agent on one feature (`limit_reached`). Deciding a proposal frees open room but not an agent's share, so one agent can neither fill a decider's queue nor lock the others out (`core/src/work_fold/feature.rs#State::feature_step`). Title 1 to 120 bytes and text 1 to 2048, refused before the fold (`tracker/src/tracker/tools.rs#check_sizes`); known secret shapes are redacted. A closed feature refuses it |
| `/v1/work/rulings/finding` | `item`, `text` | Leave a fake open question to hold a feature red; fill the thread so people cannot write | Agent token only, as for a proposal. Writes a `finding` thread entry whose source is the held item and attempt (`tracker/src/tracker/features.rs#Tracker::agent_feature_note`). A finding is not a `question`, so it never holds the light, answers no entry, is at most 5 an attempt, 20 ever from one agent and 100 unresolved on a feature (`limit_reached`); a decider resolving a finding frees room, and the feature-wide count is of unresolved ones only. That leaves the rest of the 500-entry thread to people. A decider resolves it like any entry. Text is redacted. Findings come back to agents in `work_context` as text the holder of any item under the feature wrote |

### Person routes

All of them need a person token (`tracker/src/http.rs#person`). An agent or
ingest token gets 403. The fold then checks the record, and sizes are checked
in `check_sizes` (`tracker/src/tracker/tools.rs#check_sizes`).

| Route | Record | Check beyond the token |
|---|---|---|
| `/v1/work/records` | Any kind a person may write. A kind the tracker does not know is refused | The fold refuses the kinds a person may not write: see [Records on work.events](#records-on-workevents). Feature records, and a `proposed` of kind `feature`, are `403` `org_admin_only` for anyone but an org admin (`tracker/src/http.rs#records`), because the fold cannot tell an owner or decider from another person. The strings are held to 4 KiB when the record is appended, including progress `branch` and `pr`, `triaged.why`, `imported` fields and a rules target (`tracker/src/tracker.rs#sync_ready`) |
| `/v1/work/proposals/accept` | `accepted` | Tier 0 to 3 (`core/src/work_fold.rs#step_record`) |
| `/v1/work/proposals/edit` | `edited` | Only before acceptance (`core/src/work_fold.rs#step_record`). `depends_on` and `split` need format 17 and the `proposal` offset of the standing answer, so an edit cannot land on an answer triage replaced; dependencies must be distinct existing items other than the item and its triage item (`core/src/work_fold.rs#step_record`). Lists are bounded as for triage (`tracker/src/tracker/tools.rs#triage_lists`) |
| `/v1/work/proposals/reject` | `rejected` | Only a proposal never accepted (`core/src/work_fold.rs#step_record`) |
| `/v1/work/proposals/undo-admission` | `admission_undone` | Person only, and only an acceptance the triage policy made on an item no agent has held (`core/src/work_fold.rs#step_record`). The item returns to Triage with triage's answer and the policy never accepts it again (format 25) |
| `/v1/work/questions/answer` | `answer` | Only the open question; a `moves_to` target and title are bounded (`core/src/work_fold.rs#check_then`). Evidence as for an agent's answer. Known secret shapes redacted from the text, choice and title (`tracker/src/tracker/tools.rs#person_answer`) |
| `/v1/work/tier` | `tier_changed` | Tier 0 to 3, item open (`core/src/work_fold.rs#step_record`) |
| `/v1/work/note` | `human_input` | Item exists; an `attempt` must be one of the item's (`core/src/work_fold.rs#step_record`). Text inline up to 4 KiB (`tracker/src/tracker/tools.rs#check_sizes`). Known secret shapes redacted (`tracker/src/http.rs#note`) |
| `/v1/work/close` | `closed` | Item exists (`core/src/work_fold.rs#step_record`) |
| `/v1/work/unlink` | `unlinked` | Item exists (`core/src/work_fold.rs#step_record`) |
| `/v1/work/relate`, `/v1/work/unrelate` | `related`, `unrelated` | Person only in the fold too, both items exist (`core/src/work_fold.rs#step_record`). Format 18 |
| `/v1/work/budget` | `budget_set` | Person only in the fold too (`core/src/work_fold.rs#step_record`). A feature root is refused (`feature_item`) for every caller, so this route cannot lift a feature's ceiling or zero its budget; only `feature_budget_raised` changes one |
| `POST /v1/work/workers` | `worker_started` | Agent token only, and not a worker's: the fold refuses a worker that starts workers (`core/src/work_fold.rs#step_record`). The name must be `<supervisor>-<suffix>` (`tracker/src/http.rs#worker_start`); agent names have no `-`, so it is never an agent's (`core/src/names.rs#worker`). The supervisor's token hash is logged with it. Caps per supervisor and per team (`tracker/src/tracker/workers.rs#start_worker`), 64 per supervisor in the fold. The token is 256 random bits, returned once; only its SHA-256 is logged. Vendor, profile and model are 1 to 64 bytes with no control or text-direction characters. Format 21 |
| `POST /v1/work/workers/stop` | `worker_stopped`, `released` | The worker's own supervisor or a person (`core/src/work_fold.rs#step_record`). The token fails once the record is applied (`tracker/src/tracker/workers.rs#refresh_workers`), and the hold goes back in the same call with `supervisor_gone`, no try spent (`tracker/src/tracker/workers.rs#release_held`). A release that did not land is retried by every sweep (`tracker/src/tracker/workers.rs#release_stopped_holds`), and meanwhile the fold refuses any write by the stopped worker (`core/src/work_fold.rs#check_worker`) |
| `POST /v1/work/workers/finish` | `worker_finished`, `released` | A worker's own token only: an agent without workers, a supervisor and a person get 403 (`tracker/src/http.rs#worker_finish`). The fold takes it only from an agent actor acting for its live supervisor, so a person or supervisor cannot end a worker this way, and a second finish is `bad_worker` (`core/src/work_fold.rs#step_record`). A hold it still has goes back with `worker_finished`, which spends the try, so finishing over and over cannot hand a poison item back free (`tracker/src/tracker/workers.rs#finish_worker`); the response names a release that failed, and the sweep retries it. Format 24 |
| `POST /v1/work/workers/alive` | `worker_alive` | A supervisor's own agent token only: a worker's token and a person get 403 (`tracker/src/http.rs#worker_alive`). The tracker drops every name that is not a live worker of the caller before writing, and the fold refuses a note that names another supervisor's or a stopped worker (`tracker/src/tracker/workers.rs#workers_alive`, `core/src/work_fold.rs#step_record`). At most 64 names, one write a minute from `kbl-mcp`. The note is only a claim the supervisor makes about its own workers' processes, and the dashboard shows it as that. Format 26 |
| A supervisor revoked, removed or given another token | `worker_stopped`, `released` | The tracker stops every live worker of that identity and releases its holds with `supervisor_gone`, no try spent (`tracker/src/tracker/workers.rs#stop_workers`): at once on revoke (`tracker/src/tracker.rs#revoke`), and on a 5 s check otherwise, only on evidence (`tracker/src/teams.rs#stop_orphans`) |
| A worker name and an agent name, in any order | refused | Worker names are `<supervisor>-<suffix>`, split at the first `-`, and agent names have no `-` (`core/src/names.rs#worker`): no agent added before, after or after a revoke can take a worker's name, no worker takes an agent's, and one supervisor cannot name another's worker. From format 21 the fold refuses an agent record under a name with a `-` that is not that live worker (`core/src/work_fold.rs#check_worker`), and a stopped name is never reused (`core/src/work_fold.rs#step_record`). A hold is acted on only by the name that took it, never its supervisor or a sibling |
| `POST /v1/work/workers/exchange` | none | No bearer: the code is the credential. A code is 256 random bits, made only for a start with `exchange: true`, kept in memory by its SHA-256, traded once (removed on the first try, good or not) and for 10 minutes; at most 1024 wait at once (`tracker/src/http/exchange.rs#Codes::redeem`). A start with `exchange` answers no token, and a replayed one answers no code, so one token never has two codes (`tracker/src/http.rs#worker_start`) |
| `GET /v1/work/workers` | none | An agent sees only the workers it started; a person sees all (`tracker/src/http.rs#worker_list`) |
| A worker's token | `sup` on every record | Resolved from the team's log, live workers only, and only while the supervisor's name still has the token hash logged at the start, so a supervisor removed and added again with a new token does not get its old workers (`tracker/src/teams.rs#supervisor_is`). `sup` is set from the state, never the payload (`tracker/src/tracker.rs#append_expecting`), and the fold refuses a worker record without it (`core/src/work_fold.rs#check_worker`). A worker reaches only its supervisor's grants (`tracker/src/tracker/workers.rs#grant_name`) |
| `/v1/work/prices` | `price_set` | Person only in the fold too, plain model name, and never effective before it is written, so a price cannot reprice usage already charged (`core/src/work_fold.rs#step_record`). `as_of` must be a real `YYYY-MM-DD` or the price is refused as `bad_price`; it only labels the price. An `expected_price` (a price, or `{"none": true}` for no price) that does not match what is in effect for the model and unit when the new price starts is refused as `price_changed` before the append, under the write lock, so a stale save cannot overwrite a price it never saw (`tracker/src/tracker.rs`, `price_is_expected`). Without it nothing is checked, so a client that omits it can still overwrite. Format 8, or 9 with `as_of`, so refused until a person raises the log |
| `/v1/work/rules` | `rules_set` | Person only in the fold too (`core/src/work_fold.rs#step_record`). 8 KiB of text, 20 checks of 500 bytes, 500 scopes (`core/src/work_fold.rs#step_record`). The tracker never runs a check; the agent does |
| `/v1/work/flag`, `/v1/work/unflag` | `flagged` | Person only in the fold too, item open and accepted, and the flag must change (`core/src/work_fold.rs#step_record`). Format 7, so refused until a person raises the log. A held item stops only once its holder finishes or releases (`core/src/work_fold.rs#needs_you`) |
| `/v1/work/redo` `{item, from_attempt, at, note?}` | `forked_from` | Person only in the fold too. The item must be open and not held, with no redo waiting; the attempt and the decision must exist on it; at most two attempts stay open; the root's `redos_per_item` bounds the count, so a person cannot start unlimited work. A red check on the open pull request needs a note newer than the failure (`tracker/src/tracker.rs#retry_has_note`). The route adds nothing `/v1/work/records` did not already accept from a person |
| `/v1/work/retry` | `retried` | Person only in the fold too, item open, held by nobody, and its open attempt used its tries and is not done; anything else is `no_change`, so a call cannot reset a count that is not stopping the item (`core/src/work_fold.rs#step_record`). Format 10 |
| `/v1/work/snooze` `{item, until_ms}` | `snoozed` | Person only in the fold too, item open and waiting on a person. `until_ms` must be after the record and at most 30 days past it, so one call cannot hide an item for good (`core/src/work_fold.rs#step_record`). It hides the item from My queue only, for the wait it was set on, and is not an action on the wait. Format 10 |
| `/v1/work/block` `{item, reason, until_ms?, resource?}`, `/v1/work/lift-block` | `block_set`, `block_cleared` | Person only in the fold too, item open. A block needs a time, a resource or both; the time must be after the record and at most 366 days past it, the resource 1 to 64 plain characters, the reason non-empty and at most 300 bytes, so one call cannot hold an item for good by accident (`core/src/work_fold.rs#step_record`). A repeat and a lift of nothing are `no_change`. Format 16, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`). A claim on an item whose block holds is refused as `blocked`, judged at the claim's own time (`core/src/work_fold.rs#step_record`), and the tracker skips such an item before it asks (`tracker/src/tracker.rs#direct_claim`) |
| `/v1/work/classify` `{item, item_type?, area?, size?}`, a `vocabulary` on `/v1/work/rules`, `item_type`, `area` and `size` on `/v1/work/triage` | `edited`, `rules_set`, `triaged` | A type or area outside the team's vocabulary is refused as `bad_class` and the whole answer lands nothing; values are 1 to 40 plain characters, a list holds 32 distinct values, and a team with no list accepts no type or area (`core/src/work_fold.rs#step_record`). A person's value is never replaced by triage or an intake rule, and upstream's labels and milestone are written by the tracker's ingest only, never mixed with a person's edit (`core/src/work_fold.rs#step_record`). Format 19, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`). A filter on them only narrows what an agent may take and is read from the root (`tracker/src/tracker/selection.rs`) |
| `needs` on `/v1/work/triage` and `/v1/work/classify`, `needs` in a `vocabulary` on `/v1/work/rules`, a `capabilities` list on `/v1/work/next` and `/v1/work/peek` | `triaged`, `edited`, `rules_set` | Each need must be listed in the team's vocabulary or the whole record is `bad_class`; a set holds at most 8 plain values of at most 40 characters, and triage and the tracker cannot replace a person's set (`core/src/work_fold.rs#step_record`). Format 20, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`). Capabilities are read per call and never stored: at most 32 plain words, matched without regard to case. An agent is handed an item only when its capabilities cover the root's needs for a fix, test or resume (`core/src/work_fold.rs#can_take`), on every path that claims from the state (`tracker/src/tracker/selection.rs#Filter::matches`), and a claim from a polled record whose item gained a need after the candidates were read is acked instead (`tracker/src/tracker.rs#claim_from`). A call that cannot take a ready item claims from the state, so its record is not polled (`tracker/src/tracker/selection.rs#skips_for_needs`) |
| `/v1/work/lift-resource` `{resource}` | `resource_lifted` | Person only in the fold too. It ends only blocks that still hold on an open item and name exactly that resource; a block on another resource, a time-only block, an ended block and a closed item are left as they were, and a call that lifts nothing is `no_change` (`core/src/work_fold.rs#step_record`). The name is 1 to 64 characters (`bad_block` otherwise). Format 20 (`core/src/work_fold.rs#format_gate`) |
| `POST /v1/work/flakes` `{flake, check, pattern?, issue}` | `flake_set` | Person only in the fold too. The check name is 1 to 200 bytes, the issue 1 to 200, a pattern 1 to 200; at most 100 entries; replacing an entry keeps its hit count (`core/src/work_fold.rs#step_record`). Format 22 |
| `POST /v1/work/flakes/clear` `{flake}` | `flake_cleared` | Person only in the fold too; clearing an entry that is not listed is `bad_flake`. Format 22 |
| `GET /v1/work/flakes` | none | Person only (`tracker/src/http.rs#flakes`): the flake list with each entry's hit count |
| `/v1/work/park`, `/v1/work/unpark` | `parked` | Person only in the fold too, item open, and parking needs an item that waits on a person; a repeat is `no_change` (`core/src/work_fold.rs#step_record`). Hides the item from My queue until it waits for a new reason, which shows it again (`core/src/work_fold/human_wait.rs#hide_covers`). It does not change the item's stage or what an agent may claim. Format 10 |
| `/v1/work/unblock` `{item, to}` | `unblocked` | Person only in the fold too, item open, and `to` must be a dependency that still holds the item; a link that holds nothing is `no_change` (`core/src/work_fold.rs#step_record`). Drops the same edge `unlink` drops, so the item can be claimed once nothing else holds it. Format 10 |
| `/v1/work/request-review` `{item, reviewer}` | `review_requested` | Person only in the fold too, item open, `reviewer` 1 to 100 bytes with no control character, and the item's request open upstream and not approved; a repeat of the same ask is `no_change` (`core/src/work_fold.rs#step_record`). It writes a note on the item and never touches `pr_status`; it is dropped when upstream answers or the request changes (`core/src/work_fold.rs#step_record`). Format 11 |
| `/v1/work/request-changes` | `changes_requested` | Person only in the fold too, same conditions as the ask, and a repeat is `no_change` (`core/src/work_fold.rs#step_record`). Starts no redo and holds nothing back. Format 11 |
| `/v1/work/mark-merged` | `merge_marked` | Person only in the fold too, item open and reporting a request that upstream shows neither open nor closed without a merge (`core/src/work_fold.rs#step_record`). It closes the item as merged, as a person's `closed` with `merged` already does, so it adds no power; the tracker never merges. Format 11 |
| `/v1/work/rate-summary` `{item, attempt, accurate}` | `summary_rated` | Person only in the fold too, the attempt must exist and be finished, and the same mark again is `no_change` (`core/src/work_fold.rs#step_record`). A closed item can still be marked. It changes nothing the fold acts on: no stage, claim or wait. Format 11 |
| `/v1/work/take` `{item}` | `taken` | Person only in the fold too, item open and accepted, and already the caller's is `no_change` (`core/src/work_fold.rs#assign`). The assignee is the token's person, so a person can only take for themselves. It keeps the item out of Ready, so no agent claims it, and leaves any hold as it is (`core/src/work_fold.rs#needs_you`). Format 12 |
| `/v1/work/reassign` `{item, to}` | `reassigned` | Person only in the fold too, same conditions as a take (`core/src/work_fold.rs#assign`). `to` must be a person of the token's team, by its token file or the org log, or the call is `not_member`, on this route and on `/v1/work/records` alike (`tracker/src/http.rs#as_person`); the fold does not read the org log. `to` may be an agent of the team that is not revoked, also checked there; it is `bad_assignee` on a log below format 13 (`core/src/work_fold.rs#step_record`). Only a person assigns an agent, so an agent cannot route work to itself or away from another. Format 12, an agent from 13 |
| `/v1/work/steer` `{item, attempt, text}` | `steered` | Person only in the fold too, item open and held, and `attempt` must be the one held (`core/src/work_fold.rs#step_record`). Text over the inline limit is refused, as for a note (`tracker/src/tracker/tools.rs#check_sizes`). It adds a note to that attempt, as `human_input` with an attempt does, so it gives a person no power a note does not. Format 12 |
| `GET /v1/work/queue` | None: reads the fold | Person only. Lists what waits on a person, oldest wait first, then tier, at most 1000 entries per call (`?limit=`, default 200) (`core/src/work_fold/human_wait.rs#State::queue_for`). An item assigned to another person is left out; that hides nothing, since `GET /v1/work/items` lists every item of the team. An item a person snoozed or parked is left out while the wait they hid continues. A read, so no request key |
| `GET /v1/work/items`, `GET /v1/work/items/{item}` | None: reads the fold | A person sees every item of the team, as the dashboard does from `work.events` (`tracker/src/http.rs#items`) |
| `GET /v1/work/agents` | None: reads the org log and token file | Person only. The names of the team's agents that are not revoked, so a person can pick one to assign; no token hash, holds or who added it, which stay on the org admin's `GET /v1/teams/{team}/agents` (`tracker/src/http.rs#team_agents`) |
| `GET /v1/work/items/{item}/history` | None: reads `work.events` | Records about the item, at most 500 per answer and 20,000 read, page by page from Felix (`tracker/src/tracker/reads.rs#HISTORY_PAGE`). Payloads come back as logged, with no redaction at read time. Secrets and agent text are cut only in records written since the log started redacting, so older records return as written. The same person can already read `work.events` itself, so this shows nothing new |
| `GET /v1/work/metrics/time-to-human` | None: reads the fold | Counts and percentiles of how long items waited on a person, for the whole team, from records a person can already read. No item ids and no names of who acted, so it adds no per-person figure. `days` is clamped to 1 to 366 and the answer is built from at most 20,000 kept waits (`core/src/work_fold/human_wait.rs#KEPT_WAITS`) |
| `GET /v1/work/metrics/summary-trust` | None: reads the fold | Counts of the summary marks a person wrote in a window and of finished attempts with no mark, for the whole team, from records a person can already read. No item ids and no names of agents, models or who marked, so it adds no per-person figure; a team with one reviewer still shows that reviewer's marks. `days` is clamped to 1 to 366 and the answer is a fixed set of integers (`core/src/work_fold/trust.rs#summary_trust`). A mark counts once, by its latest write |
| `/v1/work/features` | `feature_created` | A triager or above (`tracker/src/tracker/features.rs#Tracker::feature_create`). The role is the org log's grant, or org admin by token. A person of the team's token file with no grant is an org admin without an org log, as `/v1/me` says, and a team admin with one (`tracker/src/http/features.rs#role_of`). The owner, the caller by default, must be in the team (`not_member`). At most 200 items and depth 6. The tracker makes the id, and the title is redacted. Format 30 |
| `/v1/work/features/get` | None of its own: reads the fold. Like every call, it may first write the `ruling_committed` of an accept whose answer was lost, with the accepting decider as its `by` and no request key | Any person of the team (`tracker/src/http/features.rs#role_of`): the spec, thread with its texts, every ruling, proposals, the version and the light. The ruling it may write is the one that decider already committed, written only when that accept's own `proposal_accepted` is on the log alone (`tracker/src/tracker/features.rs#Tracker::settle_accept`) |
| `/v1/work/features/owner` | `feature_owner_set` | A team admin or above (`tracker/src/tracker/features.rs#allowed`). The new owner must be in the team (`tracker/src/http/features.rs#act`) |
| `/v1/work/features/thread`, `/v1/work/features/rulings/propose` | `thread_entry`, `ruling_proposed` | A reviewer or above (`tracker/src/tracker/features.rs#allowed`). The entry and proposal numbers come from the fold, not the body. Text is redacted (`tracker/src/tracker/features.rs#Tracker::feature_act`). A thread entry is `comment` or `question`; `finding` is refused here with `agents_write_findings` whatever the role (`tracker/src/tracker/features.rs#allowed`), and a person's proposal has no source. A proposal commits nothing |
| `/v1/work/features/spec/link`, `/v1/work/features/spec/publish`, `/v1/work/features/thread/resolve`, `/v1/work/features/rulings/commit`, `/v1/work/features/rulings/supersede`, `/v1/work/features/proposals/accept`, `/v1/work/features/proposals/reject` | `spec_linked`, `spec_published`, `thread_resolved`, `ruling_committed`, `proposal_accepted`, `proposal_rejected` | Only someone who may decide (`tracker/src/tracker/features.rs#may_decide`): the feature's owner, a team admin or org admin, or a person whose decider grant covers the feature's repo, an empty grant meaning every repo of the team. A decider narrowed to another repo is refused, and so is a viewer, reviewer or triager with no grant. The grant is read from the org log under the caller's name (`tracker/src/org.rs#Org::decider_in`), never from the body, and the member role alone adds nothing. A grant is matched as the source before the first `:` and the repo after it, against the feature's own source and repo, so a source that contains `:` cannot borrow another's grant. Narrowing by repo limits a viewer, reviewer or triager who holds only a grant; a team admin and org admin decide on every repo, and a triager who creates a feature is its owner by default (or may name another member) and so can commit on it whatever their grant. A person the org log gives no role in the team, including one whose role was revoked, is refused on every feature route with `not_a_team_person`, even if the token file names them (`tracker/src/http/features.rs#role_of`); only a tracker with no org log lets the token file's people act, as org admins. An agent or ingest token gets 403. The check runs under the write lock against the feature as folded, before anything is appended (`tracker/src/tracker/features.rs#Tracker::feature_act`), so a refused call writes nothing. The committer is the token's person. A commit or accept whose `expected_version` is not the set's version is `409` `rulings_moved`, writes nothing and answers with the set as it is now. Ruling numbers come from the fold. Unknown body fields are refused, so an `affects` is not silently dropped before stale work is built. Text is redacted |
| `/v1/work/features/proposals/accept` | `proposal_accepted` then `ruling_committed` | Both records are folded on a copy of the state first, so a refusal of either writes nothing, and they go in one conditional append (`tracker/src/tracker/features.rs#Tracker::write_logged`). Felix answers a written batch whole. After a lost answer it may hold only the first record. The tracker keeps the ruling in memory and, under the write lock before each later write of its own and on any call once its state matches the log, writes it if that `proposal_accepted` is at the offset the accept expected, so nothing it writes lands between the two (`tracker/src/tracker/features.rs#Tracker::finish_parked`). A ruling the fold refuses by then, or another record at that offset, drops the entry, and no unrelated call is answered with its error (`tracker/src/tracker/features.rs#Tracker::settle_accept`). If the tracker stops, or another tracker takes the lease, before the ruling is written, the reservation stays, holds the light red and refuses other commits, and a decider finishes it with `rulings/commit` and `from_proposal` |
| `/v1/work/features/spec/publish` | `spec_published`, and a `split` item the fold opens | Whoever may decide, as above, and no one else: an agent or ingest token gets 403, so an agent can neither publish nor move the published commit. Body `{feature, commit, covers?, resplit?}`; an unknown field is a 422. `commit` is at most 64 bytes and `covers` at most 40 numbers, refused before the fold takes them (`tracker/src/tracker/tools.rs#check_sizes`), and the fold then needs 40 lowercase hex digits and known rulings, so a list is never walked before its length is known (`core/src/work_fold/feature.rs#State::feature_step`). The first commit of a spec, or one sent with `resplit`, opens one `split` item under the feature, paid from the feature's budget at depth 1. A later commit opens none, so a typo fix does not send an agent to read the spec again; the same commit sent again with no new cover and no `resplit` is `no_change`, so a loop cannot fill the log. A budget that cannot pay still takes the publish, flags the feature over budget so the light is red, and the answer says `split_refused`; the owner raises the budget and publishes with `resplit` (`core/src/work_fold/feature.rs#State::open_feature_item`). A feature keeps at most 200 published commits: the oldest leaves and its covers move to the next, but only those of rulings still current, so a ruling it wrote in stays covered, a superseded one is dropped, and the carried list never outgrows the current ruling set (`core/src/work_fold/feature.rs#State::feature_step`). The ids of the `split` and `spec_update` items the fold opens start with `fx-`, and from format 30 a `proposed` naming an id with that prefix is refused (`feature_item`) from any actor, so nobody can take an id before the fold derives it; a derived id that is somehow taken opens nothing and costs no budget, and `split` in the answer names only an item that is a `split` under that feature (`core/src/work_fold.rs#propose`, `core/src/work_fold/feature.rs#State::published_split`). The `split` is the agent's to claim; it can post `split` children, which draw from the budget and obey the depth cap like any other, but it cannot publish or create a feature. Nothing here fetches the file or calls a model |
| `/v1/work/features/close`, `/v1/work/features/reopen` | `feature_closed`, `feature_reopened` | The feature's owner, or a team admin or above (`tracker/src/tracker/features.rs#allowed`). While it is closed every other feature write is `409` `feature_closed` and nothing is queued; reading still works |
| `/v1/work/features/stale` `{feature, items, why}` | `item_marked_stale` | Only someone who may decide, as for a commit (`tracker/src/tracker/features.rs#allowed`); an agent or ingest token gets 403. The items are checked by the fold under the write lock, before the append: each must be under the feature, claimed, open or done, no `rework` item and with no open rework, at most 100, none repeated (`409` `bad_affects`; the length is checked before the repeats, and the tracker refuses a longer list before the fold with `400`), and the feature's budget must pay for one rework each (`409` `over_budget`). A refused call writes nothing (`core/src/work_fold/feature.rs#State::check_marks`). `why` is redacted |
| `/v1/work/features/budget` `{feature, items?, max_depth?}` | `feature_budget_raised` | The feature's owner, or a team admin or above, not a decider (`tracker/src/tracker/features.rs#allowed`). The new totals may only go up (`budget_not_raised`), never past the ceiling of 200 items and depth 6 (`over_ceiling`), and a call that changes nothing is `no_change`. The cost and redo limits are copied from the current budget. The fold enforces the same limits (`bad_budget`): a limit never goes down and the ceiling (`MAX_FEATURE_ITEMS`, `MAX_FEATURE_DEPTH` in `kbl-core`) is never passed, so a crafted record cannot lift it. The ceiling is a constant of the build, not a setting (`tracker/src/tracker/features.rs#raise_budget`, `core/src/work_fold/feature.rs#State::feature_step`) |
| `/v1/work/features/rulings/writeback/retry` `{feature, ruling}` | `writeback_retried` | The feature's owner, or a team admin or above, not a decider (`tracker/src/tracker/features.rs#allowed`); an agent or ingest token gets 403. Only a failed write-back goes back in the queue (`no_change` otherwise), and at most 5 times for one ruling (`limit_reached`), so a comment that can never be posted is not a loop. The body names a ruling and nothing else: ingest posts what the commit holds, so a retry cannot change the text or the target |

### The dashboard

The dashboard's writes are the person routes above, called from the page with the
signed-in person's own token: `proposals/accept`, `proposals/reject`, `tier`, `close`
and `questions/answer`, plus `GET /v1/me` to check the token (`dashboard/src/tracker.ts`).
Settings › Sources calls the team's sources routes the same way: connections, sources, rule
templates, pause, resume, remove and checks (`dashboard/src/ui/sources-view.ts`).
The page has no authority of its own; the tracker's checks are the only checks. A write the tracker does not answer within 30 s is shown as failed with its outcome unknown, because the record may have been appended.

| Attack | Check |
|---|---|
| A crafted link sends the person's token somewhere else | The page calls only its own origin's `/v1/...` routes; no parameter names the tracker. `?team=` only picks the `/v1/teams/{team}/` path, and the tracker checks membership (`dashboard/src/writes.ts`) |
| A token left behind in the browser | Typed into a password field, kept in memory for the tab, never in the address, local storage or the view state, and dropped by Sign out in the sidebar, which also names who is signed in, or by a 401 or 403 (`dashboard/src/main.ts`) |
| Another site makes writes as the person (CSRF) | The token goes in an `Authorization` header the page sets, not a cookie, so a request from another origin carries nothing |
| An upstream title runs as script in the page | Views build elements with `dashboard/src/ui/dom.ts`, which never parses HTML |
| A bulk action does more than the person could | Each item is its own call through the same route and checks, one after another within the action, and only on marked items the view shows (`dashboard/src/list.ts`) |
| Rules typed in Settings › Sources reach a worker unchecked | The page runs `kbl-core`'s rule checks over WebAssembly only to explain a problem as it is typed; the tracker runs the same checks on every write and refuses what fails (`core/src/intake.rs#resolve_rules`) |
| A bulk pause or remove of sources does more than shown | The confirm names each marked source with its open items, and the page sends only those, at most 100 to a call as the route allows (`dashboard/src/ui/sources-view.ts`) |
| A dry-run report links somewhere else | Titles and findings are text through `dashboard/src/ui/dom.ts`; issue links are built from the vendor, the source's repo and a numeric issue, to the vendor's own `https` host (`dashboard/src/sources.ts`) |
| An undo overwrites someone else's change | Only a tier change has an undo, a new `tier_changed`, and the page offers it only while its own view of the log shows the tier it set. The tier route itself is unconditional, so a change that lands between that look and the undo is overwritten; the log keeps both |

### Ingest routes and health

The ingest routes need an ingest token (`tracker/src/http/ingest.rs#worker`).

| Route | What ingest controls | Check |
|---|---|---|
| `/v1/ingest/records` | A whole record | Only the kinds upstream sync needs (`tracker/src/tracker/ingest.rs#allowed`). Only on roots it imported (`tracker/src/tracker/ingest.rs#ingest_record_checked`). Never on a root of a source another team owns or this team removed: such a record is refused with `source_closed`, the closed set cached per org offset (`tracker/src/http/ingest.rs#closed_to`, `core/src/org_fold.rs#closed_to`). Jira roots carry no target, so this check does not reach them yet. An `imported` naming an existing prerequisite is held to the fold's format 6 checks; ingest opens that issue, and trusts a `kbl-prerequisite:` marker, only in a repo whose own rule has `open_prerequisites`, which needs issues: write there (`ingest/src/sync.rs#opening_rule`). A marker counts only in an issue by one of `own_logins`, so those credentials must not be given to agents with issue write. A worker tied to a source by `ingest_sources` in the token file acts only on that source's roots and imports only that source's issues (`tracker/src/tracker/ingest.rs#ingest_record_checked`). The `github` worker is the one exception: it may write `pr_status`, and nothing else, on a root from any source, so a Jira root's merge can be recorded (a request that opens also gets the tracker's own two review items under the root); a root's own worker still decides what upstream says about it. Once any worker is tied the tracker refuses to start unless all are, and a tied worker other than `github` lists only its own source's roots (`tracker/src/tracker/ingest.rs#ingest_roots`); with none tied, a token reaches every root. Closing as merged needs a merged status for the request the item reports (`tracker/src/tracker/ingest.rs#ingest_record_checked`, `core/src/work_fold.rs#step_record`). So does `shipped`, which is also refused once a release is recorded (`tracker/src/tracker/ingest.rs#ingest_record_checked`). An `unlinked` removes only an edge that ingest's own `linked` created, which the tracker derives from the log, so an edge from a prerequisite, an answer, a person or an agent stays; it is refused as `not_linked` or `not_ingests`, and ingest's `linked` of such an edge as `already_linked` (`tracker/src/tracker/ingest.rs#ingest_record_checked`); ingest writes one only from a complete listing of the issue's links (`ingest/src/sync.rs#link`). An `accepted` with `triage_skipped` is a rule's choice to admit a root with no triage child; it reaches only the worker's own source's roots like every other record (`tracker/src/tracker/ingest.rs#ingest_record_checked`). Context text up to 4 KiB (`tracker/src/tracker/ingest.rs#ingest_record_checked`); a context write with the text the entry already holds, on an entry no agent wrote, is not logged, so repeated lost saves cannot grow the log; the stored text is read back with no lock held, a read that fails refuses the write, and an entry whose stored text retention trimmed has its current text written, since there is nothing to compare and skipping would lose it (`tracker/src/tracker/ingest.rs#ingest_record_checked`). Other strings are held to 4 KiB by the append check (`tracker/src/tracker.rs#append_expecting`); ingest cuts titles itself (`ingest/src/sync.rs#cut_title`). Of the feature records it may write an upstream `ruling_proposed`, a `spec_fetched`, a `proposal_source_changed`, and the outcome of a ruling's comment as `writeback_posted` or `writeback_failed` and no other: a `ruling_committed`, an accept, a reject, a publish or a close is `not_allowed` (`tracker/src/tracker/ingest.rs#allowed`), and the fold takes the same three kinds from the tracker's actor only for ingest's use, so a crafted record through `/v1/work/records` cannot pass as upstream either (`core/src/work_fold/feature.rs#State::feature_step`). A worker tied to a source writes about that source's features only (`wrong_source`), and never in a repo the team closed, a spec's own repo included (`source_closed`). The tracker numbers an upstream proposal, redacts its text and bounds every upstream string before the fold reads it (`tracker/src/tracker/ingest.rs#ingest_record_checked`, `tracker/src/tracker/tools.rs#check_sizes`) |
| `/v1/ingest/roots` | Nothing | Read only |
| `GET /v1/ingest/features` | Nothing | Read only. An ingest token only (`tracker/src/http/ingest.rs#worker`). Lists open features of the worker's own source when its token is tied to one, and leaves out a feature or a spec whose repo the team closed (`tracker/src/tracker/ingest.rs#ingest_features`). The worker names its source and repos, and the list is cut to them before it is limited, so another worker's features never take its places; it pages after the last feature the worker read and wraps, so every feature is listed within a few polls. At most 100 features a page, 3 unfetched commits each, and 5 queued write-backs each, which carry the committed title and text, the committer and the ruling it supersedes, and nothing else of the ruling. A closed feature is not listed, so ingest reads nothing for it |
| `POST /v1/ingest/specs` | The bytes of a spec copy | An ingest token only (`tracker/src/http/ingest.rs#worker`). At most 256 KiB (`too_big`), stored under its own content hash with a put-if-absent in the team's cache, so the same bytes store once and nothing already stored is replaced, and only while some open feature has a published commit still waiting for its copy (`not_wanted` otherwise), so the store is not a place to put anything else (`tracker/src/tracker/ingest.rs#ingest_spec_put`). The copy is data shown as plain text; nothing reads it as a record. A `spec_fetched` may name only a copy stored here (`no_such_copy`) |
| `POST /v1/org/records` | `format_raised`, `connection_set` or `budget_set` from someone who is not an org admin, or another kind past its own route's checks | Org admins only, checked before the body is read; any other kind is refused with `kind_not_allowed`; 512 KiB body (`tracker/src/http/org.rs#org_record`) |
| `GET /v1/ingest/backoff/{pool}`, `PUT /v1/ingest/backoff/{pool}` | A token holding a pool off that its team does not spend, a long hold, or a pool entry that grows the cache | The caller must be an ingest token whose team has a connection in the pool, and a token tied to a vendor only that vendor's (`tracker/src/http/ingest.rs#pool_for`, `core/src/org_fold.rs#team_spends_pool`). The wait is capped at an hour and the later time wins, written with a version check, so a shorter wait never shortens one (`tracker/src/org/backoff.rs#MAX_BACKOFF_MS`, `tracker/src/org/backoff.rs#raise_pool_backoff`). One entry per pool that a connection names, so the table is bounded by the org's own pools. Answers are relative, so no worker's clock is trusted. A token of a team in the pool can stop that pool for an hour; every worker in a pool shares one vendor limit and is trusted with it |
| Ingest request budget | Two workers spending one pool past its limit, or a stale share | A worker's share is the pool's hourly budget times the sources it holds over the sources the pool serves, and a source it is handing over is not counted, so the shares of workers that have heard their leases sum to at most the pool (`ingest/src/budget.rs#Budget::hourly`, `ingest/src/lease.rs#Lessee::serving`). A worker with no lease has a share of one request an hour and polls nothing. The source count comes back on every heartbeat answer, read with the leases it renews, so a source added or removed in the pool changes the denominator at the same moment as the leases and a count from an older config answer cannot overspend (`tracker/src/http/ingest/leases.rs#heartbeat`, `ingest/src/budget.rs#Budget::set_leases`). A stale share lasts to the next heartbeat, 30 s give or take 20%; the pool's kept-back fifth absorbs it. Wakes spend only the wake part of the kept-back share (`ingest/src/budget.rs#Budget::read_floor`) |
| `GET /v1/ingest/config` | Another team's or group's connection, or a held poll that pins the tracker | The connection is looked up in the caller's own team only, by the group it names, and a token tied to a vendor sees only a connection to that vendor (`tracker/src/http/ingest.rs#connection_for`). The `ETag` is a digest of the answer, so another team's records do not wake it into a full answer. A held poll gives back its team call slot and waits on one watch of the org view (no Felix reads). At most 256 are held per team and 1,024 in all; past that a poll is refused with `429` and `Retry-After`, so one team cannot take every slot and no worker spins. A view the org lease no longer backs answers `503` (`tracker/src/http/ingest.rs#config`). The answer carries the connection's secret reference, never a secret, and the rules of each running source the worker holds or is assigned; paused sources are left out of `sources`, so no lease or poll reaches them (`tracker/src/http/ingest.rs#config_answer`). A worker that says its file has rules (`managed=file`) is refused `409` `config_conflict` in a team with connected sources, so the file and the tracker cannot both steer one team. Checks a team admin queued come with the answer only for the connection's own sources, and each goes to one worker: the one whose heartbeat holds its lease, or for a paused source its rendezvous owner (`tracker/src/http/ingest/leases.rs#check_runner`). A held poll re-reads the team's check entry at most every 5 s, one small cache read |
| `PUT /v1/ingest/checks/{id}` | A report for a check of another team's source, a forged or huge report, or one that overwrites another | An ingest token of the team, and a token tied to a vendor only for a source on a connection to that vendor (`tracker/src/http/sources/checks.rs#report`). The id is 128 random bits, read only by the config answer and the team's people. At most 64 KiB a report, written with a version check into the team's one check entry, and a check keeps its first report. Reports are advice shown to the team's own admins, never records, and expire after an hour (`tracker/src/http/sources/checks.rs#REPORT_TTL_MS`). The worker builds the report with `kbl-ingest check`'s code behind its read-only transport, so a check cannot write upstream (`ingest/src/check.rs#ReadOnly::send`), and cuts it to fit (`ingest/src/queued.rs#trim`) |
| `PUT /v1/ingest/leases` | A worker taking a source another worker polls, another team's source, or growing the live-worker table | The sources come from a connection of the caller's own team naming the group, and the leases sit in that team's namespace (`tracker/src/http/ingest/leases.rs#heartbeat`). A lease is written only with a version check and moves only once released or past its 90 s expiry and a further 30 s take margin, with the epoch raised on every take (`core/src/lease.rs#step`, `core/src/lease.rs#next`, `core/src/lease.rs#Lease::free`). Group membership is one version-checked cache entry, so every tracker assigns the same way, and a leave releases by the leases the cache records for the worker, even when its membership write fails (`tracker/src/http/ingest/leases.rs#join`, `tracker/src/http/ingest/leases.rs#heartbeat`). A leave also marks that worker run as gone for 10 minutes, so a renew it sent earlier that lands late cannot bring it back (`tracker/src/http/ingest/leases.rs#Membership`). The instance is agent-free worker input; at most 256 live workers per group, past that `429` (`tracker/src/http/ingest/leases.rs#MAX_MEMBERS`). Expiry is by the tracker's wall clock. Assumption: tracker clocks agree within 30 s; the take margin is the headroom for that, and for requests still in flight |
| Ingest upstream calls (lease fence) | Two workers calling the vendor for one source across a lease handover | Every vendor HTTP request passes the worker's fence in the transport (`ingest/src/lease.rs#Gate::send`): none once its last successful renew, timed from when it was sent, is 60 s old by the monotonic or the wall clock, whichever ran further (so a suspend counts; `ingest/src/lease.rs#Lessee::left`), and none into a connection source it does not hold, or into a repo the connection does not name, except a `GET` about a pull request there (`ingest/src/lease.rs#Lessee::open_for`, `ingest/src/lease.rs#read_elsewhere`). Repos match sources as the vendor compares names. A comment write-back the fence cut short has an unknown outcome: it is retried without counting a try, and the retry looks for the comment's hidden mark before it posts (`ingest/src/source.rs#mark`). A request in flight is cancelled when the fence closes, so paging stops at it. A worker stops its heartbeat before it sends its leave (`ingest/src/lease.rs#leave`). 60 s is 30 s inside the tracker's expiry, and a new holder waits a further 30 s take margin |
| `GET /v1/ingest/state/{source}`, `PUT /v1/ingest/state/{source}` | The saved cursor for a source | The name is a key (`tracker/src/tracker/ingest.rs#ingest_state`). 4 MB at most (`tracker/src/tracker/ingest.rs#ingest_save`). Saved only if nobody saved since the version read (`tracker/src/tracker/ingest.rs#ingest_save`). A token tied to a source by `ingest_sources` reads and saves only that source's state and is refused with 403 for another's (`tracker/src/http/ingest.rs#load`); an untied token reaches any source's state, which is fine with one worker |
| `/healthz` | Nothing | No token. Answers `ok` and nothing else |
| `GET /` | Nothing | No token. Answers a fixed JSON naming the service, its version and `/healthz`; no config, tokens or state (`tracker/src/http.rs#index`) |

### Team routes

Every route above acts in one team, the team of the token, and only reaches
that team's tracker: its fold, its lease and its Felix connections
(`tracker/src/teams.rs`). The team comes from the token's entry, never from the
body (`tracker/src/http.rs#from_request_parts`). Today there is one team, `KBL_NAMESPACE`,
and the token file's callers belong to it.

| Route | Fields the caller controls | What they could steer | Check |
|---|---|---|---|
| `/v1/teams/{team}/{*rest}` | `team`, and the inner route's own fields | Act in a team the token is not in; reach a route that has no team form | Only `work/`, `ingest/`, `agents`, `members`, `connections`, `sources` and `rule-templates` routes are served under it (`tracker/src/http.rs#in_team`). The named team must be one the token belongs to; any other, existing or not, answers `404` with `unknown_team`, and the token is checked first (`tracker/src/http.rs#from_request_parts`). The route's own token and field checks then apply as above. Tested with two teams in `tracker/src/http/tests.rs` |
| `/v1/me` | None | Learn other teams | Person token only. Answers only the teams the token is in (`tracker/src/http.rs#me`) |
| `GET /v1/org/teams`, `POST /v1/org/teams` | `team`, `display_name` on `POST` | Create a team, or adopt a namespace that already holds another team's data; list the org's teams | Org admin only: a person of the token file. An agent or ingest token gets `403` with `org_admin_required` before the body is read, and the body is capped at 4 KiB (`tracker/src/http/org.rs`). The name follows the key rule and is not `kbl`. A name already on `org.events` writes nothing and answers `created: false`. The tracker only serves the namespace: Felix grants on it come from `kbl-tool team create`, run with the org admin's own Felix sign-in. Without `KBL_ORG_NAMESPACE` it answers `404` with `teams_off` |

A person token in more than one team gets `400` with `team_required` on a path
without a team. A team takes at most `KBL_TEAM_INFLIGHT` calls at once and
answers `503` with `team_busy` over that (`tracker/src/teams.rs#admit`), so one
team's load does not hold the others' calls; waiting `work_next` calls have
their own pool, so they cannot starve a holder's `extend`. A slot is taken
before the body is read, so a slow upload holds one of its own team's slots
only. A team that loses its lease answers `503` alone. Without teams on, the process
exits when every team has lost its lease. With teams on, a team that lost its
lease, or could not start (its log has a record of a newer format), answers
`503` with `team_unavailable` and is started again in the background with a
fresh fold; the process exits only when the org lease has been lost for 60
seconds. Either way it exits at once if a team's maintenance panics
(`tracker/src/teams.rs`).

Each team's tracker, and the org writer, exchanges its ID token for Felix
tokens narrowed to its own namespace (`tracker/src/felix.rs`), so a record
sent on the wrong team's connection is refused by the broker.

### Sign-in routes

Single sign-on through the tracker ([the design](design/sign-in.md)). The
tracker is a broker between the dashboard and the identity provider (Entra ID,
Keycloak, any OIDC provider, or GitHub), and the issuer of the tokens the
dashboard, felix-gateway and, through the Felix control plane, Felix itself
accept. These routes are served only when `KBL_SIGN_IN_FILE` is set, and
answer `404` otherwise (`tracker/src/http/auth.rs#not_configured`). None of them puts a
token in a URL or a log line.

| Route | Fields the caller controls | What they could steer | Check |
|---|---|---|---|
| `/v1/auth/providers` | None | Learn the set-up | Names and labels only, no client ids or secrets (`tracker/src/auth.rs#SignIn::providers`) |
| `/v1/auth/login/{provider}` | `provider`, `return` | Send the browser to an IdP the tracker did not choose, or back to another site (open redirect); fill memory with logins | The IdP's address comes from the sign-in file only. `return` must be a path on the dashboard's own origin, else `/` (`tracker/src/auth.rs#safe_return`). Each login draws a single-use `state`, a `nonce` and a PKCE S256 verifier and seals them, with the return path and a 10-minute expiry, into an HttpOnly cookie (AES-256-GCM, key derived from the signing key) that binds them to the browser. The tracker keeps nothing per start, so no number of starts can refuse a sign-in (`tracker/src/auth.rs#SignIn::start`, `tracker/src/auth/login.rs#Sealer::open`). A failed IdP discovery is remembered for 30 s, with one fetch at a time, so starts cannot each wait on a down IdP (`tracker/src/auth/provider.rs#Provider::meta`) |
| `/v1/auth/callback/{provider}` | `code`, `state`, `error`, the login cookie | Finish someone else's login (login CSRF), replay a code or a state, forge or reuse an ID token, sign in with an email the IdP never verified, or as someone the tracker does not know | The state must match the one sealed in the browser's login cookie, for the same provider and within 10 minutes (`tracker/src/auth.rs#SignIn::opened`). Every answer clears the login cookie. The state is claimed before the code goes to the IdP, so a second callback with it is refused; the claim is given back only when the IdP refused the code (`tracker/src/auth.rs#SignIn::finish`, `tracker/src/auth/provider.rs#Provider::trade`). The used set is capped and evicts the entry closest to expiry, never refusing a fresh state; the IdP's single-use code backs it, also after a restart (`tracker/src/auth.rs#SignIn::claim`). The code is traded server-side with the client secret, the verifier and the exact redirect URI. The ID token must be signed by a key in the IdP's JWKS (`tracker/src/auth/jwt.rs#Parts::signed_by`), with `iss`, `aud`, `azp`, `exp`, `iat` and the nonce checked (`tracker/src/auth/provider.rs#Provider::check_claims`). The email must be verified (`email_verified`, or for GitHub the primary verified address), and from an allowed domain when the file lists any (`tracker/src/auth/provider.rs#Provider::email`). The email must belong to a person in the token file; nobody is created (`tracker/src/http/auth.rs#callback`). Failures go back as a fixed code, never the IdP's text |
| `/v1/auth/refresh` | The refresh cookie, `Origin` | Mint tokens from another site (CSRF); keep a stolen cookie working; stay signed in after removal from the team | The cookie is HttpOnly, `SameSite=Strict` and scoped to `/v1/auth`, and the call needs the `x-kbl-auth` header, which a cross-site form cannot set, and a matching `Origin` when sent (`tracker/src/http/auth.rs#same_site`). Every refresh rotates the cookie; the one before works for 5 s, for other tabs and a retry after a lost response, and gets the current cookie back; a later use of it ends the session (`tracker/src/auth.rs#SignIn::refresh`). The person must still have that email in the token file (`tracker/src/teams.rs#Teams::still_has`). Sessions end after `refresh_ttl_secs` (12 h by default); at most 16 per person and 10 000 in all |
| `/v1/auth/logout` | The refresh cookie | Sign someone else out | The same CSRF checks; ends only the session whose current or previous cookie is sent (`tracker/src/auth.rs#SignIn::logout`) |
| `/v1/auth/agent-token` | The bearer token | Get an ID token for another agent, or for a person; keep one after the worker ends | Agent or worker token only; the subject is the caller's own team and name, from the token file or the org log (`tracker/src/http/auth.rs#agent_token`). The token lasts 5 minutes and its audience is `agent_audience`, which must differ from the tracker's and the gateway's (`tracker/src/auth.rs#SignIn::agent_token`). A stopped worker's token is refused like on every route |
| `/.well-known/openid-configuration` | None | Point a relying party at other keys | The issuer and `jwks_uri` come from the sign-in file (`tracker/src/auth.rs#SignIn::discovery`) |
| `/.well-known/jwks.json` | None | Learn a private key | Public halves only: `kty`, `crv`, `x`, `y`, `kid`, `alg`, `use` (`tracker/src/auth/jwt.rs#Keys::jwks`) |

The tracker accepts its own access tokens as bearer tokens wherever it
accepts a person token. One counts only when signed by a current or previous
key with ES256, issued by this tracker for audience `kbl-tracker`, unexpired,
and its session still open (`tracker/src/auth.rs#SignIn::person`); `alg: none`
and HMAC are refused (`tracker/src/auth/jwt.rs#Keys::verify`). It then acts as
that person only in the teams whose token file names them
(`tracker/src/teams.rs#Teams::who`), so a person removed from a team loses it
at once, and loses the session at the next refresh.

The signing key is the most valuable secret here: whoever holds it can mint
an ID token for any `person:` or `agent:` subject of this issuer, which the
Felix control plane accepts. It is read from a file of mode 600 or 400
(`tracker/src/auth/settings.rs#read_secret`). Felix keys grants on
`sha256(issuer|subject)`, so the key cannot speak for a principal of the
corporate IdP or any other issuer, and a tracker-issued subject has only the
roles an admin granted it. Tokens for the gateway last as long as access
tokens (15 minutes by default).

## Metrics endpoint

Each service can serve Prometheus metrics on a port of its own, off until an
address is set ([metrics.md](metrics.md)). The API listener never serves it.

| Route | Who can call it | What it could steer | Check |
|---|---|---|---|
| `/metrics` | Anyone who can reach the port. No token | Nothing: it is read only. It could leak what the metrics hold, or be used to count calls and watch timing | Loopback only unless `--metrics-allow-remote` says the port is the scraper's alone (`metrics/src/serve.rs#check_listen`). The flag is a promise the process cannot check. Labels are route templates, tool names, the source adapter's name, team names and fixed result words, so an item id, title, agent or person name, repo, issue text and token never reach the exposition (`tracker/src/http.rs#observe`, `mcp/src/metrics.rs#tool_finished`). A client cannot mint labels: an unknown tool is `unknown` and an unusual method is `other`. Residual: team names and per-route counts are visible to a scraper, and a scraper learns when agents are busy |


## Ingest

| Route | Who can call it | What it could steer | Check |
|---|---|---|---|
| `/webhook` | Anyone who can reach the port | Make ingest spend GitHub requests; inject data | A webhook carries no data into the tracker, it only wakes the poll. HMAC signature, and an empty secret refuses everything (`ingest/src/webhook.rs#hook`). A repeated delivery id is dropped (`ingest/src/webhook.rs#hook`), which stops GitHub's own redeliveries and nothing else: the signature covers the body, not the delivery id, so a captured body can be sent again under a new id. Without TLS in front, anyone on the path can capture one; ingest listens only on loopback unless a TLS proxy is declared. What bounds a replay is that wakes are spaced (`ingest/src/webhook.rs#hook`) and a wake only starts a poll |

### What ingest believes

An agent names its pull request in `/v1/work/progress`. Ingest reads that
request only when all of these hold, so the name alone steers nothing.

| Attack | Check |
|---|---|
| Name a request in another repo | Only the issue's own repo, and only a repo an intake rule names (`ingest/src/sync.rs#may_write_to`) |
| Name a stranger's request | Only a request one of our own logins opened (`ingest/src/sync.rs#linked_request`, `ingest/src/github.rs#pull_request`, `ingest/src/gitlab.rs#pull_request`) |
| Name an old merged request | Created after the item's first claim, and tied to the item by the branch `kbl/<item>` or a closing reference (`ingest/src/sync.rs#linked_request`) |
| Name a request for a Jira root so the GitHub worker records its merge | The same author, age and default-branch checks, but the branch only (a closing reference names GitHub issues), in a repo one of the GitHub worker's own rules names (`ingest/src/sync.rs#foreign_pull_requests`). The worker writes `pr_status` and nothing more; the tracker refuses the rest of its records for a root of another source (`tracker/src/tracker/ingest.rs#ingest_record_checked`), and a status for a request the item did not report as `wrong_pr` (`core/src/work_fold.rs#step_record`) |
| Merge into a side branch, or merge its own work | A merge counts only into the default branch and not by one of our logins (`ingest/src/github.rs#pull_request`); on GitLab also a named merger (`ingest/src/gitlab.rs#pull_request`) |
| Approve its own work | Reviews count only from owners, members and collaborators, never the author (`ingest/src/github.rs#review_state`) |
| Post a green status itself | Statuses from our own logins are ignored; a failed or partial read is pending, never green (`ingest/src/github.rs#check_state`) |
| Post a green check run with our own App's token | A check run by an App whose `<slug>[bot]` is one of our logins is ignored (`ingest/src/github.rs#check_state`) |
| Name another item's request in other letter case | The tracker records the casing an open item already uses, so the fold refuses it as `pr_in_use` (`tracker/src/tracker.rs#canonical_pr`) |
| Get a stranger's request turned into a draft | Write-back uses the same repo and author checks (`ingest/src/sync.rs#write_back`) |
| Name a spec file outside the repo, or a commit that is not one | Ingest reads a feature's spec only in a repo its own rules name, at a 40-digit lowercase hex commit, by a path of plain segments with no `.`, `..`, empty segment, backslash or control byte, percent-encoded in the URL, and only at most 256 KiB as UTF-8, read with a byte cap and a timeout; anything else is no copy and wedges nothing (`ingest/src/github.rs#file_at`, `ingest/src/github/transport.rs#read_capped`, `ingest/src/sync/features.rs#copy_specs`) |
| Mark a comment as a ruling proposal without write access | A proposal comes only from a comment someone reacted to with the proposal reaction who holds `admin` or `write` on the repo, asked of the API; an unclear answer is no. A rocket counts only when it came after the comment's last edit, so a writer's rocket on a version they did not see marks nothing and an edit asks for a new one. Comments already proposed, our own and empty ones are skipped before any request, at most 500 others are looked at and 20 confirmed ones kept a read, and each comment's first 100 rocket reactions are read, so non-writers' rockets can neither hide a writer's nor use up the candidates. A login's access is asked once a poll (`ingest/src/github.rs#proposal_thread`, `ingest/src/github.rs#marker_with_write`, `ingest/src/github.rs#may_write`) |
| Fill a decider's queue from a noisy issue, or make a repo take the room of others | A poll adds at most 5 proposals to a feature, 20 in a repo and 100 in all, and the fold keeps 10 open from upstream on a feature, and at most 20 in all from one marking writer, apart from the agents' room; a rejection frees open room and never a writer's share, and one writer's share does not stop another's (`ingest/src/sync/features.rs#features`, `core/src/work_fold/feature.rs#State::check_upstream`) |
| Redirect a ruling's comment to another repo or issue, or post one the source was not given | The target is the issue the feature named at creation, in the feature's own repo, which one of the worker's rules names; a feature that names an issue in another repo is not posted to, and a feature in a repo the worker's rules do not name is not listed to it. The post goes through the lease fence like any write, into a repo the worker holds (`ingest/src/sync/features.rs#post_decisions`, `ingest/src/lease.rs#post_decision`). Only committed rulings are queued (the fold queues one with its commit), only on a feature with an upstream issue, and a closed feature is not listed, so no comment follows a close |
| Ping people, close issues or inject markup through a ruling's text | The comment copies the committed title and text and words nothing itself. Both go inside a code fence longer than any run of backticks in them, so they render as plain text and cannot close the fence. Control and direction characters are dropped, and `@`, a `#` before a digit and an HTML comment opener are broken with an invisible space as well, for a reader that ignores the fence. The text is at most 2 KiB from the fold. Ingest adds the committer's key, which is a plain name, the ruling number and the feature id, and ends with its hidden mark (`ingest/src/sync/features.rs#decision_comment`) |
| Make a ruling's comment post twice, or never | The fold queues one write-back per committed ruling and takes `writeback_posted` once (`duplicate`). Before it posts, the source lists the issue's comments and looks for one of our own logins whose last line is the ruling's mark, so a post whose answer was lost, a crash before the record, a restart and a second worker find it and record it instead of posting (`ingest/src/github.rs#post_decision`). Someone else's comment with the mark, or one of ours that only quotes it, does not count. A thread it cannot read, or one too long to be read whole, is not posted to, because the earlier comment could hide there; it ends as a failed write-back instead |
| Wedge ingest, the queue or the light with a comment that cannot be posted | At most 3 comments a feature, 5 a repo and 20 in all a poll (`ingest/src/sync/features.rs#features`). A refusal (403, 404, 410, 422, a source that cannot comment) is recorded as `writeback_failed` at once. Other errors are retried after 2, 4 and 8 polls, then recorded failed, so nothing loops. A failed write-back is shown on the feature, leaves the queue, and is put back only by its owner or an admin, 5 times at most. The light never reads write-backs. A rate limit or a closed fence ends the poll without counting a try |
| Be taken for the author of a proposal by our own comment | The comment is posted by one of ingest's own logins, which a proposal never comes from, so a rocket on it proposes nothing (`ingest/src/sync/features.rs#propose_from_comments`) |
| Hide instructions in an issue or comment | Not stopped: the text is the work. Intake rules choose whose issues get in, text is cut to fit a record (`ingest/src/sync.rs#cut`), our own comments are skipped (`ingest/src/sync.rs#on_comment`), and an edit after triage shows as "changed upstream" |

## MCP tools

`kbl-mcp` runs on the agent's side. The work tools call the tracker with the
agent's token, so the tracker row is the check. The task tools write to Felix
with the agent's Felix token, so Felix grants are the check.

| Tool | Goes to | Check |
|---|---|---|
| `work_next` | `/v1/work/next` | Tracker row |
| `work_peek` | `/v1/work/peek` | Tracker row. It reads the ready items and writes nothing |
| `work_extend` | `/v1/work/extend` | Tracker row |
| `work_complete` | `/v1/work/complete` | Tracker row |
| `work_release` | `/v1/work/release` | Tracker row |
| `work_post` | `/v1/work/post` | Tracker row |
| `work_link` | `/v1/work/link` | Tracker row |
| `work_context` | `/v1/work/context` and `/v1/work/context/add` | Tracker rows. Artifacts are shown only if the bytes hash to the id (`mcp/src/tasks.rs#read_blob`) |
| `work_progress` | `/v1/work/progress` | Tracker row |
| `work_finding` | `/v1/work/finding` | Tracker row. The tool also limits `severity` and `verdict` to their words (`mcp/src/server.rs#item_or_held`) |
| `work_triage` | `/v1/work/triage` | Tracker row. The tool limits `unclear` to its three words |
| `work_verdict` | `/v1/work/verdict` | Tracker row. The tool limits `verdict` to merge or block |
| `decide` | `/v1/work/decide` | Tracker row. Known secret patterns are cut before long text is stored as an artifact (`mcp/src/tasks.rs#content`) |
| `record_step` | `/v1/work/step` | Tracker row. Known secret patterns are cut before long text is stored as an artifact (`mcp/src/tasks.rs#content`) |
| `edit` | `/v1/work/edit` | Tracker row. Known secret patterns are cut before long text is stored as an artifact (`mcp/src/tasks.rs#content`) |
| `work_ask` | `/v1/work/ask` | Tracker row |
| `work_answer` | `/v1/work/answer` | Tracker row |
| `work_rules` | `/v1/work/rules/read` | Tracker row |
| `work_rulings` | `/v1/work/rulings` | Tracker row. Read only; `ack: true` writes `rulings_seen`. The deciding tools are not exposed to agents at all |
| `work_propose_ruling` | `/v1/work/rulings/propose` | Tracker row. Writes a proposal as the agent that holds the item; it commits nothing and the tool has no way to ask for a commit. The deciding tools are not exposed to agents at all |
| `work_feature_finding` | `/v1/work/rulings/finding` | Tracker row. Writes a `finding` entry, which never holds the light |
| `run_info` | Nothing | Reads its own settings |
| `supervise_start` | `/v1/work/peek`, `/v1/work/workers`, and a configured command or hook | Tracker rows for every call, so the tracker's worker caps bind; the pool asks for at most 64 (`mcp/src/supervise.rs#start`). Templates are argv arrays run without a shell; only `{model}`, `{worker}`, `{mcp_config_path}` and `{workdir}` are filled, never in the program, and each value is checked first: a model is 1 to 64 of a narrow set and never starts with `-`, and no value may hold a brace (`mcp/src/supervise/config.rs#check_template`, `mcp/src/supervise/config.rs#check_model`, `mcp/src/supervise/render.rs#fill`). Nothing from an item reaches a template. The worker's process gets an empty environment plus `pass_env`, which may name no `KBL_` variable (`mcp/src/supervise/config.rs#check_env_name`, `mcp/src/supervise.rs#spawn`). Its token is only in its MCP config, written mode 600 in a mode 700 directory with no existing file or link followed (`mcp/src/supervise/render.rs#write_private`), and removed when it stops. A hook gets a one-time code, never a token (`mcp/src/supervise.rs#call_hook`), over https or loopback only. The top-up starts no more workers than ready items no idle worker waits for, stops a round on `worker_cap`, starts at most 8 per round, and pauses after 3 failed or short-lived workers or launches in a row (`mcp/src/supervise.rs#top_up`, `mcp/src/supervise.rs#note_end`). Each round stops the live workers the tracker lists that the pool does not track, such as a start whose answer was lost (`mcp/src/supervise.rs#adopt`) |
| `worker_finish` | `/v1/work/workers/finish` | Tracker row: only a worker's token is taken, and it ends that worker and no other (`mcp/src/work.rs#finish_worker`) |
| `supervise_stop` | `/v1/work/workers/stop` | Tracker row. The stop is sent before the process is killed, so the token dies first, and the kill takes the worker's whole process group, or its Job Object on Windows (`mcp/src/supervise/tree.rs#Tree::kill`). Only `bad_worker` (already stopped) counts as done; any other refusal or failure is sent again each round (`mcp/src/supervise.rs#stop_worker`) |
| `supervise_status` | `GET /v1/work/workers`, `/v1/work/peek` | Tracker rows. Reads only, except that each round drops a hook worker the tracker shows ended from the pool (`mcp/src/supervise.rs#reap`). The last log line of a worker that ended badly is text its process wrote, so it is data and not an instruction: it is cut to 300 characters without control characters (`mcp/src/supervise.rs#last_log_line`) |
| `task_post` | The run's tasks stream and run log | **None** beyond access to the run ([#29](https://github.com/GetFelix/KBL/issues/29)). Known secret patterns are cut from the title (`mcp/src/tasks.rs#post`) and the body (`mcp/src/tasks.rs#content`) |
| `task_claim` | The run's `workers` group | Felix hands a task to one member. An artifact body is shown only if its bytes hash to the id (`mcp/src/tasks.rs#read_blob`). The two-attempt limit is in `kbl-mcp` only (`mcp/src/tasks.rs#claim`, [#39](https://github.com/GetFelix/KBL/issues/39)). A task of a format newer than the worker reads is handed back, not run (`mcp/src/tasks.rs#claim`); a writer in the run can post one, and each hand-back uses a delivery until Felix dead-letters it. Known secret patterns are cut from the error text of every `refused` record, the dead-letter and run log gap notes included (`mcp/src/tasks.rs#refuse`) |
| `task_complete` | The results cache, artifacts and run log | First result wins by a put-if-absent in Felix. Who may write: **None** (#29). Known secret patterns are cut from the result (`mcp/src/tasks.rs#complete`) |
| `task_release` | The `workers` group and run log | `kbl-mcp` only releases the task it holds (`mcp/src/tasks.rs#holding`). In Felix: **None** (#29). Known secret patterns are cut from the reason (`mcp/src/tasks.rs#release`) |
| `task_give_up` | The `workers` group and run log | Same, and the reason too (`mcp/src/tasks.rs#give_up`) |

## Person MCP tools

`kbl-mcp person` is a second server, for a person's own MCP host. It is started
with a person's tracker token in `KBL_PERSON_TOKEN`, a variable the agent server
never reads, and serves only the tools below. The agent server has none of them
and is never given that token, so an agent cannot reach a person route through
either server. `kbl-mcp person` refuses to start unless the tracker names the
token's owner as a person (`mcp/src/person.rs#connect`), so an agent's
token yields no tools. Its calls go to the same routes the dashboard uses with
that token: the tracker refuses an agent's token on every one of them
(`tracker/src/http.rs#person`), writes the record under the person's name,
and keeps the call inside the token's team (`--team` puts it in the path). A
tool refuses a parameter it does not list and a value of the wrong kind before
the call is made (`mcp/src/person.rs#check`).

| Tool | Goes to | Check |
|---|---|---|
| `my_queue` | `GET /v1/work/queue` | Person only (`tracker/src/http.rs#person`) |
| `accept_proposal` | `POST /v1/work/proposals/accept` | Person only (`tracker/src/http.rs#person`) |
| `undo_admission` | `POST /v1/work/proposals/undo-admission` | Person only (`tracker/src/http.rs#person`) |
| `reject_proposal` | `POST /v1/work/proposals/reject` | Person only (`tracker/src/http.rs#person`) |
| `answer_question` | `POST /v1/work/questions/answer` | Person only (`tracker/src/http.rs#person`) |
| `set_tier` | `POST /v1/work/tier` | Person only (`tracker/src/http.rs#person`) |
| `flag_item` | `POST /v1/work/flag` | Person only (`tracker/src/http.rs#person`) |
| `unflag_item` | `POST /v1/work/unflag` | Person only (`tracker/src/http.rs#person`) |
| `add_note` | `POST /v1/work/note` | Person only. Known secret patterns are cut by the tracker before the note is stored (`tracker/src/http.rs#note`). Text over the inline limit is refused by the tool, since this process has no Felix to store an artifact in |
| `redo_from_decision` | `POST /v1/work/redo` | Person only (`tracker/src/http.rs#person`) |
| `retry_item` | `POST /v1/work/retry` | Person only (`tracker/src/http.rs#person`) |
| `snooze_item` | `POST /v1/work/snooze` | Person only (`tracker/src/http.rs#person`) |
| `block_item` | `POST /v1/work/block` | Person only (`tracker/src/http.rs#person`) |
| `lift_block` | `POST /v1/work/lift-block` | Person only (`tracker/src/http.rs#person`) |
| `lift_resource` | `POST /v1/work/lift-resource` | Person only (`tracker/src/http.rs#person`); one record lifts every block on one resource |
| `classify_item` | `POST /v1/work/classify` | Person only (`tracker/src/http.rs#person`); the fold refuses a value outside the team's vocabulary, and a person's value is never replaced by triage or a rule |
| `park_item` | `POST /v1/work/park` | Person only (`tracker/src/http.rs#person`) |
| `unpark_item` | `POST /v1/work/unpark` | Person only (`tracker/src/http.rs#person`) |
| `unblock_item` | `POST /v1/work/unblock` | Person only (`tracker/src/http.rs#person`) |
| `relate_items`, `unrelate_items` | `POST /v1/work/relate`, `/v1/work/unrelate` | Person only (`tracker/src/http.rs#person`) |
| `request_review` | `POST /v1/work/request-review` | Person only (`tracker/src/http.rs#person`) |
| `request_changes` | `POST /v1/work/request-changes` | Person only (`tracker/src/http.rs#person`) |
| `mark_merged` | `POST /v1/work/mark-merged` | Person only (`tracker/src/http.rs#person`) |
| `rate_summary` | `POST /v1/work/rate-summary` | Person only (`tracker/src/http.rs#person`) |
| `take_item` | `POST /v1/work/take` | Person only (`tracker/src/http.rs#person`) |
| `reassign_item` | `POST /v1/work/reassign` | Person only, and `to` a person or a live agent of the team (`tracker/src/http.rs#as_person`) |
| `steer_agent` | `POST /v1/work/steer` | Person only (`tracker/src/http.rs#person`) |
| `close_item` | `POST /v1/work/close` | Person only (`tracker/src/http.rs#as_person`); the tool and the dashboard offer only `dismissed` and `completed`, the route takes any close reason |
| `edit_proposal` | `POST /v1/work/proposals/edit` | Person only; a dependency or split edit is checked against the proposal offset by the fold (`tracker/src/http.rs#as_person`) |

`my_queue` returns raw item text to the host model. Tool names and routes are static, so that text cannot change which calls exist, but hosts should treat it as untrusted.

## Records on work.events

Only the tracker appends. "Agent" below means a record written for an agent's
token, "tracker" one the tracker or ingest wrote, "person" one from a person's
token. A kind an actor may not write is refused with `actor_not_allowed`.

| Kind | Who may write | Check |
|---|---|---|
| `imported` | Tracker, person | Not an agent; one per upstream id (`core/src/work_fold.rs#step_record`). From format 6 it may name an existing item only if that item is an open root made by a `prerequisite` record, not a deferred finding, that a person accepted after the raise, the issue is in the repo it targets, and it has no upstream issue yet (`core/src/work_fold.rs#attach_upstream`) |
| `proposed` | All | An agent needs to hold the parent, and draws budget (`core/src/work_fold.rs#propose`). A `feature` or `spec_update` item is refused from every actor (`feature_item`): only `feature_created` makes the first and only a committed ruling makes the second, so no generic route opens spec work without the ruling's checks. A `review` item only from the tracker, under an open root that reports the same request, 8 per root (`core/src/work_fold.rs#check_new_review`, `core/src/work_fold.rs#check_new_review`) |
| `triaged` | Person, or the agent holding the item's triage child | `core/src/work_fold.rs#may_triage`. An agent writes it through `/v1/work/triage` |
| `intake_tier` | Tracker, and so ingest | `core/src/work_fold.rs#step_record`. Only the tracker's role, and only on an unaccepted root; it is the last choice for the tier an accept takes, after a person's and triage's. Format 25 |
| `admission_undone` | Person | `core/src/work_fold.rs#step_record`. Refused for the tracker and agents (`actor_not_allowed`), and as `not_admissible` for an item the policy did not accept, one an agent held, or one already taken back. It only returns the item to Triage: it closes and rejects nothing. Format 25 |
| `accepted` | Tracker, person | `core/src/work_fold.rs#step_record`. Its `admitted_by` field, the triage policy rule that accepted a root, is accepted only from the tracker's own sweep (the ingest route refuses it, `tracker/src/tracker/ingest.rs#allowed`), and only for an imported root whose triage item finished with an answer that is plain: not unclear, not a duplicate, no split or dependencies, not edited, not stale, and no person's accept, close or take-back before it (`core/src/work_fold.rs#policy_blocker`). A person or an agent carrying it is `actor_not_allowed`; a person's own `accepted` clears it. A policy can only accept, never reject, close or lower a tier. Format 25. Its `triage_skipped` field, the rule that admitted a root without triage, is accepted only from the tracker (so only ingest, under its own source's ties) and only on a root with no children; a person or an agent carrying it is `actor_not_allowed`, so no one else can make a stage look like a rule's decision. It changes no stage and is shown only (`core/src/work_fold.rs#step_record`) |
| `prerequisite` | The holding agent | `core/src/work_fold.rs#prerequisite`. Not closed, except from format 5 a `released` wait on merged or completed work with no release (`core/src/work_fold.rs#prerequisite`). With `triage`, the agent holding that triage item writes it for the item under triage, and keeps its claim (`core/src/work_fold.rs#prerequisite_holder`). Format 3, so refused until a person raises the log |
| `shipped` | Tracker, person, ingest | Only a done item (`core/src/work_fold.rs#step_record`). Ingest only on a root it imported whose reported request has a merged status, and not once a release is recorded (`tracker/src/tracker/ingest.rs#ingest_record_checked`). The worker, not the tracker, checks that the release is published and not a draft or prerelease, and that GitHub says its tag contains the merge commit. A person's `shipped` replaces the release recorded before, ingest's included (`core/src/work_fold.rs#step_record`), and a reopen clears it (`core/src/work_fold.rs#step_record`) |
| `linked` | All | An agent only inside one tree (`core/src/work_fold.rs#agent_may_link`) |
| `unlinked` | Tracker, person | `core/src/work_fold.rs#step_record` |
| `related`, `unrelated` | Person | Items exist, an item is not related to itself, at most 20 per item (`core/src/work_fold.rs#step_record`). Format 18, so refused until a person raises the log. Holds nothing back |
| `context` | All | An agent only on work it holds (`core/src/work_fold.rs#step_record`). An agent replaces only its own entries (`tracker/src/tracker/tools.rs#context_add`) |
| `finding` | The agent holding a review item | `core/src/work_fold.rs#finding`. Bounded and capped as the route above |
| `review_verdict` | The agent holding a final review | `core/src/work_fold.rs#step_record`, `core/src/work_fold.rs#step_record`. Open fixes block a merge (`core/src/work_fold.rs#step_record`) |
| `claimed` | Agent, written by the tracker on a delivery | `core/src/work_fold.rs#step_record` |
| `progress` | Holder | `core/src/work_fold.rs#step_record` |
| `done` | Holder | `core/src/work_fold.rs#step_record` |
| `released` | Holder, or the tracker on a lapse | `core/src/work_fold.rs#step_record` |
| `gave_up` | Holder | `core/src/work_fold.rs#step_record` |
| `question` | The holding agent | `core/src/work_fold.rs#step_record` |
| `answer` | Person, or the agent holding a question item | `core/src/work_fold.rs#step_record` |
| `decision` | The holding agent | `core/src/work_fold.rs#step_record` |
| `step` | The holding agent | `core/src/work_fold.rs#step_record` |
| `edit` | The holding agent | `core/src/work_fold.rs#step_record` |
| `human_input` | Tracker, person | `core/src/work_fold.rs#step_record` |
| `forked_from` | Tracker, person | Redo limit per item (`core/src/work_fold.rs#step_record`). While the item's pull request has a failed check, the tracker refuses one that names no note written since the failure (`tracker/src/tracker.rs#retry_has_note`) |
| `closed` | Tracker, person | The tracker closes as merged only on a merged status (`core/src/work_fold.rs#step_record`) |
| `rejected` | Tracker, person | `core/src/work_fold.rs#step_record` |
| `updated` | Tracker, person | Open roots only (`core/src/work_fold.rs#upstream_sync`) |
| `left_scope` | Tracker, person | Open roots only (`core/src/work_fold.rs#upstream_sync`) |
| `returned_to_scope` | Tracker, person | Open roots only (`core/src/work_fold.rs#upstream_sync`). Format 2, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`) |
| `flagged` | Person | Open, accepted items only, and only a change (`core/src/work_fold.rs#step_record`). Format 7, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`). A reopen clears it |
| `retried` | Person | Only an open item nobody holds whose open attempt used its tries (`core/src/work_fold.rs#step_record`). Format 10, so refused until a person raises the log (`core/src/work_fold.rs#step_record`) |
| `snoozed` | Person | Open items that wait on a person, ending 1 ms to 30 days after the record (`core/src/work_fold.rs#step_record`). Format 10 |
| `block_set` | Person | Open items only, with a time, a resource or both, a reason, and a plain resource name; a block that holds and says the same is not kept twice (`core/src/work_fold.rs#step_record`). Format 16 |
| `block_cleared` | Person | Open items whose block still holds (`core/src/work_fold.rs#step_record`). Format 16 |
| `resource_lifted` | Person | Ends only blocks that still hold on an open item and name exactly the resource, in one record; a lift that changes nothing is not kept (`core/src/work_fold.rs#step_record`). Format 20 |
| `flake_set` | Person | Adds or replaces one flake entry; bounded and capped as its route says (`core/src/work_fold.rs#step_record`). Format 22 |
| `flake_cleared` | Person | Takes one listed entry off the flake list. Format 22 |
| `flake_retried` | Upstream sync | Never an agent: it goes through the same check as `pr_status` (`core/src/work_fold.rs#upstream_sync`), on an open root ingest imported, and names a listed flake (`bad_flake` otherwise). It adds one hit; only a passed re-run is kept on the item. Format 22 |
| `check_failed` | Upstream sync | Tracker actor only (`core/src/work_fold.rs#check_failed`): an open root ingest imported, whose last status shows that check failing on that request (`not_failing` otherwise); bounded fields, one per request, check and head commit (`duplicate`), at most 32 per root. Ingest may not set `fix`; the tracker sets it under `auto_fix_tries` (`tracker/src/tracker/ingest.rs#allowed`). With `fix` the fold opens one `fix_check` child, paid from the root's budget, and none while one for that check is open. Format 23. `semantic_conflict` (format 29) is a flag ingest sets; it only adds a note to the fix's purpose and card |
| `main_status` | Upstream sync | Tracker actor only (`core/src/work_fold.rs#main_status`); bounded fields, red names its failing check and green names none (`missing_field`), at most 64 repos, and a repeat of the state is refused (`no_change`). A worker tied to a source writes only that source's (`tracker/src/tracker/ingest.rs#ingest_record_checked`). Red with no open `fix_main` for the repo opens one accepted root at tier 0 with its own budget, so a stream of reds opens one item per red-green cycle, never more. Its suspects are at most 50 roots merged since the last green. Format 28 |
| `parked` | Person | Open items only; parking needs an item that waits on a person, and only a change is kept (`core/src/work_fold.rs#step_record`). Format 10 |
| `unblocked` | Person | Only a link that still holds the item (`core/src/work_fold.rs#step_record`). Format 10 |
| `review_requested` | Person | Open items whose request upstream shows open and unapproved, with a reviewer name of 1 to 100 bytes and no control character (`core/src/work_fold.rs#step_record`). Format 11, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`) |
| `changes_requested` | Person | Open items whose request upstream shows open and unapproved, and only a change (`core/src/work_fold.rs#step_record`). Format 11 |
| `merge_marked` | Person | Open items that report a request upstream shows neither open nor closed without a merge (`core/src/work_fold.rs#step_record`). Format 11 |
| `summary_rated` | Person | An existing, finished attempt, and only a change (`core/src/work_fold.rs#step_record`). Format 11 |
| `taken` | Person | Open, accepted items; the assignee is the writer, and only a change (`core/src/work_fold.rs#assign`). Format 12 |
| `reassigned` | Person; the tracker only to clear an agent assignee | Open, accepted items, and only a change (`core/src/work_fold.rs#assign`). An agent assignee is `bad_assignee` below format 13. Format 12 |
| `steered` | Person | Open items an agent holds, on the attempt it holds (`core/src/work_fold.rs#step_record`). Format 12 |
| `reopened` | Tracker, person | Closed roots only (`core/src/work_fold.rs#step_record`). Ingest reopens only what it closed. It keeps release waits and clears the item's release, so a waiter waits for the next release |
| `attempt_closed` | Tracker, person | `core/src/work_fold.rs#step_record` |
| `tier_changed` | Person | `core/src/work_fold.rs#step_record` |
| `edited` | Person | `core/src/work_fold.rs#step_record` |
| `budget_set` | Person | `core/src/work_fold.rs#step_record`. Not for a feature root (`feature_item`), at any writer |
| `price_set` | Person | Not backdated; usage waiting for a price is charged the rest when one comes (`core/src/work_fold.rs#step_record`, `core/src/work_fold.rs#reprice`). Format 8, so refused until a person raises the log (`core/src/work_fold.rs#format_gate`) |
| `pr_status` | Tracker, person | Only for the request the item reports, bounded and consistent (`core/src/work_fold.rs#step_record`). From format 29 it may carry `mergeable`; only a tracker-written status that shows the open request `conflicting` opens an `update_branch` child, one per request while one is open, at most 16 per root, paid from the root's budget (`core/src/work_fold.rs#branch_conflict`). A person's status opens nothing |
| `source_stalled` | Tracker | 200-byte names, 64 repos (`core/src/work_fold.rs#step_record`) |
| `rules_set` | Person | `core/src/work_fold.rs#step_record` |
| `refused` | Tracker | `core/src/work_fold.rs#step_record` |
| `worker_started` | Agent, not a worker | Named `<supervisor>-<suffix>`, never reused, hash unique, 64 live per supervisor (`core/src/work_fold.rs#step_record`). Format 21 |
| `worker_stopped` | The worker's supervisor, a person, or the tracker | `core/src/work_fold.rs#step_record`. Format 21 |
| `worker_finished` | A worker, for itself | Agent actor with `sup` set, from a live worker of its live supervisor; refused as `actor_not_allowed` for anyone else, `bad_worker` once the worker has ended (`core/src/work_fold.rs#step_record`, `core/src/work_fold.rs#check_worker`). Format 24 |
| `worker_alive` | A supervisor, for its own workers | Agent actor with no `sup`; refused as `actor_not_allowed` for a worker, a person or the tracker. Every name must be a live worker of the writer, 1 to 64, else `bad_worker` for the whole note (`core/src/work_fold.rs#step_record`). Sets only `alive_ms`, which gates nothing. Format 26 |
| `feature_created` | Person | Person only: an agent or the tracker is `actor_not_allowed` (`core/src/work_fold/feature.rs#State::feature_step`). A new id, bounded fields and a budget of at least one item and depth one. The feature root is never claimed, because its stage is never Ready (`core/src/work_fold/feature.rs#State::feature_stage`), and `proposed` cannot make one, or a `rework` item, which only the fold creates beside a stale item (`core/src/work_fold.rs#propose`, `core/src/work_fold/feature.rs#State::mark_stale`). The generic `closed` and `reopened` do not apply to it (`feature_item`). The feature routes let a triager or above create one. `/v1/work/records` takes feature records from an org admin only (`tracker/src/http.rs#records`). Format 30 |
| `feature_owner_set` | Person | Person only, a change only (`no_change`) (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `spec_linked` | Person | Person only; repo and path 1 to 256 bytes, and a change only (`no_change`) (`core/src/work_fold/feature.rs#State::feature_step`). A new file clears the published commits, so commits of the old file cover nothing. Format 30 |
| `spec_published` | Person | Person only, after a `spec_linked`. The commit must be 40 lowercase hex digits, and `covers` at most 40 numbers, none repeated, each a ruling the feature has (`bad_spec`); the length is checked before the repeats, which are quadratic (`core/src/work_fold/feature.rs#State::feature_step`). The fold does not read the file, so `covers` is the publisher's statement, recorded with who made it. A ruling is covered once some published commit lists it, and the light stays red while a current ruling is not. `resplit` asks for a new `split` item. The first commit after a link opens one without asking, and a commit that repeats the last with no new cover and no `resplit` is `no_change`. Past 200 commits the oldest leaves and the covers of its still-current rulings move to the next (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `thread_entry` | Person, or an agent for a `finding` | A person writes `comment` and `question`; a `finding`, or any entry with a source, from a person is `actor_not_allowed`. An agent writes only a `finding` that names itself, an item it holds on that attempt under the feature and no entry to answer, at most 5 an attempt, 20 ever from one agent and 100 unresolved on the feature (`limit_reached`) (`core/src/work_fold/feature.rs#State::check_source`). Numbered in order (`bad_number`), text 1 to 4096 bytes, a reply names an earlier entry (`unknown_entry`), at most 500 per feature (`limit_reached`) (`core/src/work_fold/feature.rs#State::feature_step`). Text is shown as written and changes nothing but the light, where an unresolved `question` holds it red and a `finding` never does (`core/src/work_fold/feature.rs#State::feature_light`). Format 30 |
| `thread_resolved` | Person | Person only, an entry the feature has, once (`no_change`) (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `ruling_committed` | Person | Person only: an agent or the tracker is `actor_not_allowed`, so no agent can commit or supersede (`core/src/work_fold/feature.rs#State::feature_step`). `expected_version` must equal the ruling set's version or the record is `rulings_moved` and changes nothing, so two people cannot commit past each other unseen. Rulings are numbered in order; a supersede names a current ruling (`not_current`), so a chain is a line and no ruling is superseded twice; at most 40 current rulings (`too_many_rulings`). A number an accepted proposal reserved takes only that proposal's ruling. Title 1 to 120 bytes, text 1 to 2048. `affects` names at most 100 items the committer says the ruling invalidates, each under the feature, claimed, open or done, not a `rework` item and not already stale, with the budget paying for a `rework` item each; any other list is `bad_affects` or `over_budget` and the ruling is not committed either, because every check comes before the first change (`core/src/work_fold/feature.rs#State::check_marks`). An empty list, the default, touches nothing, so a wording fix cannot spend the budget. With a spec linked, a committed ruling also opens one `spec_update` item under the feature, carrying the ruling's text, the spec file and the newest published commit as context. It draws from the budget; one the budget cannot pay for is not opened and the feature goes red as over budget, but the ruling still lands, so a decision is never held back by the item count (`core/src/work_fold/feature.rs#State::open_feature_item`). Which people may commit is the tracker's check on the feature routes (`tracker/src/tracker/features.rs#may_decide`), and `/v1/work/records` takes it from an org admin only (`tracker/src/http.rs#records`). Format 30 |
| `ruling_proposed` | Person, or an agent holding an item under the feature | A person's has no `source`. An agent's must carry one that names itself, an item it holds under this feature and the attempt it holds it on, or it is `actor_not_allowed` or `not_holder`, so a proposal cannot speak for another agent or for work the writer does not hold (`core/src/work_fold/feature.rs#State::check_source`). Ingest, writing as the tracker, may write one with an `upstream` source, which no one else can: a person's or an agent's is `actor_not_allowed`, and ingest's with no source or an agent's is too. It must name the feature's own source, repo and upstream issue (`bad_spec`), a web link, a comment id no earlier proposal used even after it was decided (`duplicate`), and bounded fields (`too_long`), so a re-sync cannot repeat a proposal and an upstream value picks no id: proposals are numbered by the fold and the tracker, and an id with the `fx-` prefix is never taken from a body (`core/src/work_fold/feature.rs#State::check_upstream`). At most 10 upstream proposals open and 50 in all (`limit_reached`), counted apart from the agents', whose caps count agent sources only. At most 500 on a feature on a feature, which bounds the walks below; filling it takes at least 25 distinct agents at their share of 20, since the share counts every proposal an agent made, decided or not. The list never shrinks: closing and reopening the feature keeps it, so once full the owner's way on is a new feature, and people lose the room to propose too. For agents at most 3 open each, 30 open together and 20 in all per agent (`limit_reached`), counted from the proposals already folded, which are bounded, so nothing walks an unbounded list (`core/src/work_fold/feature.rs#State::feature_step`). Numbered in order, title and text bounded as a ruling's. A proposal commits nothing and is not in the ruling set; a released claim or a closed item leaves it open for a decider to accept or reject, and reject frees the agent's slot. Format 30 |
| `spec_fetched` | Ingest | The tracker's actor only, and only through the ingest token: a person's or an agent's is `actor_not_allowed`. It names a commit the feature published (`bad_spec`) and an artifact id, takes the first copy and refuses another for that commit (`duplicate`, `no_change`) (`core/src/work_fold/feature.rs#State::feature_step`). The tracker checks the copy was stored through its own route before it appends. It changes no light and no ruling. Format 30 |
| `proposal_source_changed` | Ingest | The tracker's actor only. An open proposal that came from an upstream comment (`not_a_proposal` for a person's or an agent's, `proposal_closed` once decided), flagged as edited with the digest of the comment now or as removed. It never touches the proposal's text, and an edit back to the original clears the flag, so there is one state per proposal and a repeat is `no_change` (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `proposal_accepted` | Person | Person only. The proposal must be open (`proposal_closed`), and `ruling` the next number with no other accept waiting for its ruling (`bad_number`), so an accept can mint one ruling only (`core/src/work_fold/feature.rs#State::feature_step`). The accept route writes it and its ruling in one append. A reservation whose ruling has not landed holds the light red (`core/src/work_fold/feature.rs#State::feature_light`). Format 30 |
| `proposal_rejected` | Person | Person only, an open proposal (`proposal_closed`), reason 1 to 1024 bytes (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `feature_budget_raised` | Person | Person only. Raises a feature's item and depth limits: neither may go down, the depth stops at 6 and the tree at 200 items (`bad_budget`), and the generic `budget_set` is refused for a feature root. It clears the spent-budget flag. Only the feature route writes it, for the owner or an admin; `/v1/work/records` takes it from an org admin only (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `item_marked_stale` | Person | Person only: an agent or the tracker is `actor_not_allowed`. A reason of 1 to 1024 bytes and 1 to 100 items, checked as an `affects` is (`bad_affects`, `over_budget`) (`core/src/work_fold/feature.rs#State::feature_step`). The ruling set and its version do not move. Format 30 |
| `rulings_seen` | Agent | Agent only, and only the holder of the item (`not_holder`): a person or the tracker is `actor_not_allowed`. The item must be under a feature (`not_a_feature`) and `version` must be one the set has reached and not below the item's built-on version (`bad_number`), so an agent can move its item up to the current set and never claim a future one or step back. It changes only what the item is shown as built on; it never makes anything stale or clears a stale mark: only an `affects` or `item_marked_stale` makes an item stale, and only its `rework` item being done, or closed by a person, ends it (`core/src/work_fold/feature.rs#State::rulings_seen`, `core/src/work_fold/feature.rs#State::is_stale`). Format 30 |
| `writeback_posted`, `writeback_failed` | Ingest | The tracker's actor only, through the ingest token: a person's or an agent's is `actor_not_allowed`, and the generic records route cannot write them for anyone. The ruling must have a write-back (`unknown_entry`; only a feature with an upstream issue queues one). Posted takes a web link of at most 512 bytes and is final: a second is `duplicate`, so two workers or a retry record one post. Failed takes a reason of 1 to 1024 bytes, redacted, and only from the queue (`no_change` otherwise); a posted record after a failed one is still taken, since the comment is there. Neither changes the light or a ruling (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `writeback_retried` | Person | Person only: ingest and agents are `actor_not_allowed`. A failed write-back only, `no_change` otherwise, and at most 5 times for a ruling (`limit_reached`) (`core/src/work_fold/feature.rs#State::feature_step`). Format 30 |
| `feature_closed`, `feature_reopened` | Person | Person only, reason 1 to 1024 bytes. While a feature is closed every other feature record on it is `feature_closed` and nothing is queued, so a reopen releases nothing (`core/src/work_fold/feature.rs#State::feature_step`). A reopen of an open feature is `not_closed`. Format 30 |
| `format_raised` | Person | Only upward, only to a format the tracker's build reads, and stamped with that format (`core/src/work_fold.rs#format_gate`). An older reader stops at it ([upgrades.md](upgrades.md)) |

## Records on the run log

A run log (`agents.log.<run>`) is written straight to Felix by `kbl-mcp`,
`kbl-run` and `kbl-tool`, each with its own Felix token. Nothing
validates a record before it lands, and `by` is what the writer says. So a
run log is a set of claims, and the dashboard marks it unverified. Who may
write which kind: **None**, tracked by
[#29](https://github.com/GetFelix/KBL/issues/29) (roles per run),
[#45](https://github.com/GetFelix/KBL/issues/45) (the publisher Felix
recorded) and [#32](https://github.com/GetFelix/KBL/issues/32) (a
grants test with a raw client).

| Kinds | Meant to be written by |
|---|---|
| `run_started` | `kbl-tool` |
| `run_ended`, `agent_up`, `model_started`, `model_call`, `budget_exhausted`, `refund_unconfirmed` | `kbl-run`, with the runtime token the model cannot reach |
| `agent_gone` | The planner's `kbl-mcp` |
| `task_posted`, `task_claimed`, `task_extended`, `task_released`, `task_done`, `task_duplicate`, `task_dead`, `task_claim_lost` | An agent's `kbl-mcp` |
| `board_put`, `board_conflict`, `lease_taken`, `lease_renewed`, `lease_released`, `lease_lost`, `message`, `refused` | An agent's `kbl-mcp` |

## Teams

Partly built ([#185](https://github.com/GetFelix/KBL/issues/185),
[design.md](design.md#teams)): the team table, the team paths and `/v1/me` are
under [Team routes](#team-routes). The rows below are the checks each later
pull request in the plan has to add. They move into the tables above as the
routes ship.

### Actors with teams

| Actor | Credential | Trust |
|---|---|---|
| Org admin | A person token with `org_admin` on `org.events`, and a Felix sign-in with `tenant.manage` for `kbl-tool` | Trusted for the whole org |
| Team member | A person token, and a role in each team they belong to | Trusted to the role's limit, in their own teams only |
| Team agent | An agent token bound to one team | Not trusted, as any agent |
| Team ingest | An ingest token bound to one team | Trusted code carrying untrusted text, for the team's own sources |

The new asset is `org.events`: who is in which team, every role and who
granted it, token hashes, sources and grants. An attacker wants a role,
a team or a token it was not given.

### Org and team routes

| Route | Fields the caller controls | What they could steer | Check |
|---|---|---|---|
| `POST /v1/teams/{team}/members` | `team`, `person`, `role`, `repos`, `subject` | Make itself or a friend admin; reach another team; take over a person by naming their OIDC subject | Admin of that team or `org_admin` (`tracker/src/http/members.rs#add`). Only `role: decider` is written so far; any other role is `role_not_supported`, so no one can grant themselves a rung through it. The person must already be a member of the team, and the grant needs org format 4, which only an org admin raises. `org_admin` is granted only by an `org_admin`. `repos` must be the team's own sources. A `subject` already on another person is refused. The Felix assignment is made with the caller's own Felix credential, so Felix refuses one outside the caller's scope |
| `DELETE /v1/teams/{team}/members/{person}/decider` | `team`, `person` | End someone else's decider grant; lock deciders out of every feature | Team admin or org admin (`tracker/src/http/members.rs#revoke`). Only the grant ends: the member keeps their role. A person who is not a decider is `changed: false` and writes nothing |
| `DELETE /v1/teams/{team}/members/{person}` | `team`, `person` | Lock out the other admins | Team admin or `org_admin`. The last admin of a team cannot be removed; an `org_admin` can always add one back |
| `POST /v1/teams/{team}/agents` | `team`, `agent` | Mint tokens without limit; take an existing agent's name and its holds | Triager or above in that team. A name in use in the team is refused, and so is a revoked one, so a new token never inherits holds. A cap on agents per team |
| `DELETE /v1/teams/{team}/agents/{agent}` | `team`, `agent` | Revoke another team's agent; free work held by others | Whoever added it, or team admin, in that team only. Releases holds only of that agent |
| `GET /v1/teams/{team}/connections`, `GET /v1/teams/{team}/sources`, `GET /v1/teams/{team}/sources/{source}`, `GET /v1/teams/{team}/rule-templates` | `team`, `limit`, `after` | Read another team's sources or a secret | Any person of the team (`tracker/src/http/sources.rs#who`). Only the team's own rows from the org fold, at most 200 a page; a connection shows its secret reference and version, never a secret (`tracker/src/http/sources.rs#list_connections`) |
| `POST /v1/teams/{team}/connections`, `DELETE /v1/teams/{team}/connections/{name}` | `name`, `vendor`, `group`, `pool`, `secret` | Point a connection at another team's secret file; drop a connection still serving sources | Team admin (`tracker/src/http/sources.rs#set_connection`). The secret is only a reference, `none` or `file:<name>`; a worker reads a `file:` name only if its own `allowed_secrets` lists it (`ingest/src/config.rs#Config::secret_file`). The connected sources are kept; removal is refused while it serves any |
| `POST /v1/teams/{team}/connections/{name}/rotate` | `name` | Bump a secret's version to make workers re-read it | Org admin (`tracker/src/http/sources.rs#rotate`); the version only rises |
| `POST /v1/teams/{team}/sources` | `connection`, `sources` with each one's `level` and rules | Pull another team's issues into its own queue; connect a repo nobody proved access to; flood the log | Org admin only until person proof exists, so the record says it had no proof (`tracker/src/http/sources.rs#connect`). 1 to 100 sources a call and a 256 KiB record; each is the connection's vendor, in its shape, owned by no other team, and saved paused; its rules are checked by the same core code the fold runs, and a refusal names the problem (`bad_rules`). Refused with `config_conflict` while a worker of the team declared file-managed rules in the last hour |
| `PUT /v1/teams/{team}/sources/{source}/rules`, `PUT /v1/teams/{team}/rule-templates/{name}` | `template`, `overrides`, `rules` | Make ingest read a repo outside the source; switch on write-back for a source connected read only; inject into an upstream query | Team admin (`tracker/src/http/sources.rs#set_rules`, `tracker/src/http/sources.rs#set_template`). 64 KiB a record. A rule's `repo` must be the source's own and a template's rules name none; a writing rule is refused on a read-only source; every vendor's rule schema is checked by core's own parser (`core/src/intake.rs#resolve_rules`), so JQL with `ORDER BY` or an ADO query that is not an id or path is refused. A template change re-checks every source naming it |
| `POST /v1/teams/{team}/sources/pause`, `POST /v1/teams/{team}/sources/resume`, `POST /v1/teams/{team}/sources/remove` | `sources` | Act on another team's sources; resume a source a file-managed worker also polls | Team admin (`tracker/src/http/sources.rs#bulk`), 1 to 100 sources a call, each connected to this team. Resume is refused with `config_conflict` while the team is file-managed. A removed source leaves the config answer at once, so its worker drops it before its next repo read |
| `POST /v1/teams/{team}/sources/{source}/check`, `GET /v1/teams/{team}/sources/{source}/check/{id}` | `draft` rules, `id` | Make ingest read a repo outside the source; fill the cache or swamp a team's workers with checks; read another team's report | Asking is for a team admin, reading for any person of the team (`tracker/src/http/sources/checks.rs#ask`, `tracker/src/http/sources/checks.rs#read`). A draft is resolved and checked for this connected source alone, as a `rules_set` would be, so its rules name no repo but the source's own and a refusal is `bad_rules` with the fold's words. At most 8 checks wait per team (`429` `too_many_checks` past it, `tracker/src/http/sources/checks.rs#MAX_PENDING`) and 16 are kept; a waiting check is dropped after 10 minutes and a report after an hour, so the team's one cache entry stays near 2 MiB. Asking again for the same rules while one waits answers that check |
| `POST /v1/teams/{team}/ingest` | `team`, `name` | Write to another team's log | Team admin. The token is bound to the team, and ingest records only for roots from the team's sources |
| `POST /v1/teams/{team}/grants` | `team`, `from_team`, `agents`, `repos`, `max_pending` | Give itself the right to file into another team | Only an admin of the receiving team (`{team}`) writes a grant. `repos` must be that team's sources |
| `/v1/teams/{team}/work/...` | `team`, and the route's own fields | Act in a team it is not in | The person must be a member with the route's role, checked before the append. An agent or ingest token with another team's path gets `unknown_team`, the same answer as a team that does not exist |

### Attacks across teams

| Attack | Check |
|---|---|
| A team's agent or viewer reads or writes another team's streams with a raw client | Felix: every grant names the team's namespace, and no team principal has anything outside it. Tested with a raw Felix client in `dev/check-teams.mjs`: a viewer of team `alpha` reads `alpha`'s `work.events` and cannot read or write `beta`'s, and the tracker's token narrowed to `alpha` cannot reach `beta` either |
| A tracker bug routes team A's record to team B's log | Each team's fold publishes only with a Felix token narrowed to its own namespace, so the broker refuses it |
| A revoked agent keeps working | The token table is the fold of `org.events`; the next call after `agent_revoked` is refused, and its holds are released |
| A removed member keeps reading the dashboard | Removing the Felix assignment revokes the person's broker tokens and ends open streams, within the control plane's sync interval |
| A cross-team prerequisite floods another team's Triage | A grant from the receiving team is needed, the filing agent's pending-proposal caps apply, and the grant can carry its own cap |
| A forged "prerequisite done" frees blocked work | `prerequisite_settled` is written only by the tracker, from the other team's fold. No route takes it from a person, agent or ingest |
| `org.events` leaks | It holds SHA-256 hashes of 32-byte random tokens, not tokens. Only the tracker and org admins can read it |
| One team's load or a broken log stops the others | A cap on calls in flight per team, and a team with a lost lease or failing Felix calls answers 503 alone: built, see [Team routes](#team-routes). A team whose log has a newer format, or that lost its lease, answers 503 and is retried in the background while the others serve. One process is still one crash for all (#124) |
| A person in two teams acts in the wrong one | Person routes name the team; a person token in several teams gets `team_required` on a path without one |

## Records on org.events

Built in `kbl-core` ([#185](https://github.com/GetFelix/KBL/issues/185)). The tracker writes `team_created`; no route writes the others yet. The tracker will be the only appender, and
it checks the caller's role before it asks the fold. The fold (`OrgState::check`)
then refuses a record the log cannot take, before the append and again on replay, so a
refused call writes nothing and an old log folds as it did. The log holds the SHA-256 of
each token and never a token. A format above the build's stops the reader.

| Kind | Who may write | Check |
|---|---|---|
| `team_created` | Org admin, through `POST /v1/org/teams`; or the tracker, adopting `KBL_NAMESPACE` when the log is empty | Name follows the key rule and is not `kbl`; repeating a team changes nothing |
| `person_added` | Org admin, team admin (route check, later) | Name and OIDC subject unique, token hash not used by any person, agent or ingest worker |
| `role_granted` | Team admin, org admin (route check, later; `tracker/src/http/members.rs#add` for `decider`) | Person and team exist; the `decider` role only with a team, only for a member of it, and only at org format 4; `org_admin` only with no team, a team role only with one; `repos` are the team's own sources; the last unscoped admin of a team cannot be demoted; an admin role covers the whole team, so a scoped one is refused |
| `role_revoked` | Team admin, org admin (route check, later; `tracker/src/http/members.rs#revoke` for `decider`) | The last admin of a team and the last org admin stay. With `role: decider` only the grant ends; any other `role` is refused as `role_scope`. Leaving a team ends the grant held in it |
| `agent_added` | Triager and above (route check, later) | Team exists; name unique in the team and a revoked name stays taken; token hash unused; 256 per team |
| `agent_revoked` | Whoever added it, team admin (route check, later) | Team and agent exist; revoking twice changes nothing |
| `source_added` | Team admin (route check, later) | One owning team per source, compared exactly (case counts); a label of 1 to 256 bytes with no control characters |
| `ingest_added` | Team admin (route check, later) | Name unique in the team, token hash unused, 32 per team |
| `grant_added` | Admin of the receiving team (route check, later) | Both teams exist and differ; `repos` are the receiver's sources; 256 per receiving team |
| `format_raised` | Org admin, through `POST /v1/org/records` (`tracker/src/http/org.rs#org_record`) | Only upward, never past the build's own format, and stamped with the format it raises to, so a reader below it stops at the raise (`core/src/org_fold.rs#check`). Every other record stamped above the log's format is refused |
| `connection_set` | Org admin, through `POST /v1/org/records` | Org format 2. Every source is the team's own, listed once, and of the connection's vendor (the vendor tie on an ingest token trusts it), so a connection cannot reach another team's repo; a source is served by one connection of its team and a group serves one connection, so one group leases it; 1,000 sources a record and 64 connections a team bound the fold (`core/src/org_fold.rs#check`) |
| `budget_set` | Org admin, through `POST /v1/org/records` | Org format 2. Calls per hour above 0, the kept-back part no larger than it, the wake cap no larger than the kept-back part |
| `sources_connected` | Org admin, through `POST /v1/teams/{team}/sources` | Org format 3. 1 to 100 sources and 256 KiB a record; each source is the connection's vendor and in its shape, owned by no other team and served by no other connection of the team; it is saved paused; its rules pass the full rule checks; a connection holds at most 1,000 (`core/src/org_fold.rs#check`) |
| `rules_template_set` | Team admin, through `PUT /v1/teams/{team}/rule-templates/{name}` | Org format 3. 64 KiB; no rule names a `repo`; every connected source naming it must still pass with the new rules; 256 templates a team |
| `rules_set` | Team admin, through `PUT /v1/teams/{team}/sources/{source}/rules` | Org format 3. 64 KiB; the source is connected to this team; a template and inline rules are not both set; a rule's `repo` is the source's own; writing rules are refused on a read-only source (`core/src/intake.rs#resolve_rules`) |
| `source_paused`, `source_resumed` | Team admin, through `POST /v1/teams/{team}/sources/pause` and `/resume` | Org format 3. 1 to 100 sources, each connected to this team. A paused source is left out of the config answer and gets no lease (`core/src/org_fold.rs#active_sources`) |
| `source_removed` | Team admin, through `POST /v1/teams/{team}/sources/remove` | Org format 3. 1 to 100 sources, each this team's own or already removed by it; the source leaves its connection and its owner is cleared, and ingest records for its roots are refused |
| `connection_rotated` | Org admin, through `POST /v1/teams/{team}/connections/{name}/rotate` | Org format 3. Only for a connection whose secret is not `none`; the version never goes down |
| `connection_removed` | Team admin, through `DELETE /v1/teams/{team}/connections/{name}` | Org format 3. Refused while the connection serves any source |

## Attack classes found in review

| Class | Example | Where it is stopped |
|---|---|---|
| Steering a field the agent does not own | Set rules, tiers or budgets; name itself on a record; move work to another repo | Role and name come from the token; person-only kinds; `moves_to` refused |
| Cross-tree links | Make another tree wait on its item | `/v1/work/link` is one tree only; a prerequisite needs a grant |
| Writes to work it does not hold | Context, progress or an answer on another agent's item | Holder checks in the fold on every agent record |
| Unbounded writes per attempt | Loop on `decide` or `record_step` to fill the log | A cap per kind per attempt, two claims per attempt, and one logged refusal |
| Forged artifacts and statuses | Bytes under another id; a green check; an approval; a release | Hash check on read; statuses come from ingest only; `shipped` is not an agent's |
| Merges into other branches | Merge into a side branch and report the item merged | A merge counts only into the default branch, by someone else |
| Budget escapes | Free questions, free prerequisites, resume work past the depth limit | Cost is charged on ask and prerequisite; depth applies to resume work. Every claim end and ask is charged at least the floor the tracker writes on it, so an agent that reports no usage still spends the root's cost budget. Naming a model with no price costs the floor only until a person prices it; then the fold draws the rest. At most 32 models wait for a price at once, so made-up names cannot grow the state without bound. Naming a cheaper model than the one used, or under-reporting tokens, is not caught until `kbl-run` measures usage |
| Secrets in what an agent reports | A token from the environment in a step's output or a diff hunk, kept on the log for as long as the item | Known secret shapes are replaced with `[redacted]` by the tracker in the free text of every record an agent writes (`tracker/src/tracker.rs#append_expecting`) and of a person's note (`tracker/src/http.rs#note`) or answer (`tracker/src/tracker/tools.rs#person_answer`), and by `kbl-mcp` before it stores an artifact (`mcp/src/tasks.rs#content`), a task result (`mcp/src/tasks.rs#complete`) or a task title (`mcp/src/tasks.rs#post`). Every record kind's fields are sorted into redacted and structured, with no default (`core/src/redact.rs#redact_record`); a progress record's `pr` and `branch` are keys the fold matches on, so only URL userinfo is cut from them. Each shape is matched on what a real one looks like, not its prefix alone, because a cut word in a record is lost for good. What still goes through: a secret with no known prefix, such as an AWS secret access key; `Bearer` followed by two spaces or a tab; quoted assignments such as `TOKEN="..."` and `"token": "..."`; `password=`; `token=` outside a URL query unless the value has a long run of mixed letters and digits; the body of a key whose lines start with anything but indentation, `>`, `+` or `-`, such as `# ` or `//` comments, or that has a `Name: value` header line over 256 bytes or one that names another key header (its header line is cut); an AWS access key id followed by anything but a second id, such as `AKIA...EXAMPLEs`; a `Bearer` token with no digits outside an `Authorization` header, or inside one when it reads as a call, a path or words joined by `-` (`Bearer correct-horse-battery-staple-token` and `Bearer AbCd.EfGh` look like prose and paths), after `AUTHORIZATION,` with no quote, or in `from_static("Bearer ...")` and `format!("Bearer ...")`, where no header name is in sight; a PEM body indented more than 128 bytes with no `END` line; a key with no `END` whose first body line is under 32 bytes, or under 64 bytes with fewer than three character classes (a 64-character hex hash after a header is cut with one more short line), whose first line is over 71 bytes with fewer than three character classes, or that has more than one blank line after its header; a one-line key with no `END` whose short last run has no `=` padding and is followed by prose; a Slack token whose secret is under 12 bytes or of one character class. The reverse also happens: `feature/xoxb-2-RotateTokensV2x` is cut as a token and `-----BEGIN PRIVATE KEY-----` named in prose is cut as a header, which loses the words and nothing else. Line breaks escaped to any depth, written as `\u000a` or `%0A` (with or without the carriage return, and with `%2B`, `%2F` and `%3D` read as base64), and a `\n\` continuation, are followed through a key body. `PRIVATE KEY` and PGP `PRIVATE KEY BLOCK` headers are keys, also URL-encoded with `+` or `%20` for the spaces (`-----BEGIN%20PRIVATE%20KEY-----`), `Proc-Type:`, `DEK-Info:` and any number of PGP armor lines before a body go with it, a `/` escaped as `\/` and `+`, `/` or `=` written as `\u002b`, `\u002f` or `\u003d` (at any depth) count as base64, a URL-encoded key pasted on one line has its runs split by `%20`, a body with its line breaks stripped goes whole, stuck to the header or after one gap, a URL-encoded byte (`%20ghp_...`, `d%3Dxoxd-...`) starts a secret like a space does, and two AWS ids joined by one byte are cut together |
| Metrics that carry content | An item title, a token or an agent's name in a label, read by anyone who can scrape | Labels are fixed words and route templates; the tests scrape after calls that carry known secrets and fail if one appears |
| Forged webhooks | Wake ingest in a loop | Signature and spacing. A captured body can be replayed under a new delivery id, and it only wakes the poll |

## Assumptions

| Assumption | What breaks without it | Check |
|---|---|---|
| Felix never cuts a record it acknowledged on `work.events`. A failover that did, with another writer refilling the offset, leaves the log ending where the tracker expects, so a resume or an extend could hand out a claim another agent holds | Two agents work one attempt | At start the tracker refuses a `work.events` that is not durable and either `Quorum` or one copy (`tracker/src/felix.rs#acks_are_durable`). A single copy also needs the broker to fsync before it acks, which the tracker cannot read ([felix#2735](https://github.com/GetFelix/felix/issues/2735)). With one copy this also relies on a record Felix never acknowledged not being readable, which holds under fsync `on_commit`. The tracker repeats the stream check on every rebuild and refuses work while it fails. KBL does not defend against Felix losing an acknowledged write |
| A read of the log's tip on `work.events` shows every acknowledged write. Felix does not promise this once `lease_free_reads` is final: a deposed `Quorum` leader may serve a read that shows less ([felix#2735](https://github.com/GetFelix/felix/issues/2735)) | A resumed or extended claim is reported live briefly after its hold ended | Wasted agent work only, never two holders: every claim is conditional on the tail, so Felix refuses it and the tracker rebuilds (`tracker/src/tracker.rs#hold_at_tip`) |

## Planned: feature spaces

The records of [feature spaces](design/feature-spaces.md#threats) and their fold are built, with a row each under [Records on work.events](#records-on-workevents), and so are the person routes, under [Person routes](#person-routes). The `decider` grant, spec publishing, the agent tools, agent and upstream proposals, the spec copy, stale work and the write-back are built too. Until the grant, only an org admin commits, or a token-file person without an org log. Their threats, including who can commit or supersede, forged upstream proposals and edited source comments, are analysed there, and each gets its row in this page with the pull request that builds it.

## Gaps

| Issue | Gap |
|---|---|
| [#109](https://github.com/GetFelix/KBL/issues/109) | Proposals draw no budget; post keys can be reused across claims |
| [#185](https://github.com/GetFelix/KBL/issues/185) | `org.events` has no record to remove a person, rotate a person's token or revoke an ingest token yet; counts of teams, people and members are not capped |
| [#120](https://github.com/GetFelix/KBL/issues/120) | No roles: every person can do everything, every agent can claim any repo's work |
| [#121](https://github.com/GetFelix/KBL/issues/121) | Tokens are long-lived |
| [#29](https://github.com/GetFelix/KBL/issues/29), [#32](https://github.com/GetFelix/KBL/issues/32), [#45](https://github.com/GetFelix/KBL/issues/45) | Any writer in a run can write any run log record under any name |
| [#119](https://github.com/GetFelix/KBL/issues/119) | Sign-in sessions live in the tracker's memory: a restart signs everyone out, and two tracker replicas would not share them. The signing key is a file, not in a KMS or HSM. An account disabled at the IdP keeps its session until the refresh lifetime ends, unless it is also removed from the token file. A Felix token the control plane issued for a tracker ID token lasts the control plane's own TTL, not the ID token's. No SAML (only through an IdP that bridges it to OIDC) and no SCIM |
