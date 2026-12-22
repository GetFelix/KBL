# Setting up ingest

Ingest is the worker that turns upstream issues (GitHub, Jira, Azure DevOps or GitLab) into work for
agents. This page takes you from nothing to a config that has been checked
against your real repository or project, before the worker ever imports
anything. The full config reference is in
[Running the ingest worker](work-tracker.md#running-the-ingest-worker) and
[Sources](work-tracker.md#sources).

You need a running tracker ([Running the tracker](work-tracker.md#running-the-tracker))
and its token file with an `ingest` entry: the ingest token is a key under
`"ingest"`, and its value names the worker.

## 1. Write a starter config

`kbl-tool source init` writes a config for one source. It asks only for what it
cannot guess, either as flags or, on a terminal, as questions.

```bash
# GitHub: issues labelled agent-ok in one repository
kbl-tool source init github --repo GetFelix/felix --out ingest.json

# Jira: issues one project's JQL picks, worked on in a GitHub repository
kbl-tool source init jira --site acme --api https://acme.atlassian.net \
  --project FEL --email kbl@acme.example --target-repo GetFelix/felix --out ingest.json
```

Without `--out` the config is printed. It will not overwrite a file unless you
pass `--force`. Options you may want:

| Flag | Default | What it sets |
|---|---|---|
| `--label` | `agent-ok` | The label that marks an issue for agents. It also names the rule. Jira uses it for the default `--jql`. |
| `--mode` | `admit` | `admit` imports a match as a root and queues its triage and augment work; `propose` puts it in Triage and queues nothing until a person accepts it. See below. |
| `--triage` | `run` | `skip` admits an already specified issue with no triage or augment item, so it is Ready to fix at once. Only with `--mode admit`. |
| `--cap` | `5` | The most open roots the rule may have. Matches over it wait upstream. |
| `--tracker-url` | `http://127.0.0.1:8790` | Where the tracker is. |
| `--token-env` | `GITHUB_TOKEN`, `JIRA_API_TOKEN` | The variable that will hold the source token. |
| `--jql` | `labels = "<label>"` | Jira only: the filter, combined with the project. |

### Mapping labels and milestones

Every imported item keeps its issue's labels and milestone, and reconcile updates them when upstream changes. A rule
can also use them when it admits an item:

```json
{ "name": "agent-ok", "repo": "GetFelix/felix", "labels_all": ["agent-ok"], "mode": "admit",
  "milestone_tiers": { "0.8": 0 },
  "label_types": { "regression": "bug", "perf": "perf" },
  "label_areas": { "disk": "storage" } }
```

`milestone_tiers` sets the tier (the lowest of this and `priority_labels` wins). `label_types` and `label_areas` set the
item's type and area from the first label upstream lists that the rule maps. The value must be in the team's vocabulary
(`vocabulary` in the standing rules), or the tracker refuses it and the item imports without it. Triage and a person
replace a mapped value. The tracker must be at format 19; until it is, the facts are written after the raise
([upgrades](upgrades.md)).

`label_needs` maps a label to something the work needs, such as `"needs-gpu": "gpu"`. An issue needs every need its
labels map to, and an agent is handed it only when it declares all of them
([work tracker](work-tracker.md#what-the-work-needs-and-what-an-agent-can-do)). The needs must be in the vocabulary's
`needs` list, or the tracker refuses the whole set and the item imports without it. Triage and a person replace a
mapped set, and a label that is later removed upstream does not remove a need already set. This needs format 20.

### What admit and propose do

With `admit`, a match is imported as a root and its children come with it: a triage item and an augment item are
queued first, so agents are handed that work before any fix. The root becomes ready to fix once a person accepts the
triage, or a [triage policy](work-tracker.md#accepting-routine-triage-by-policy) rule does. That is why a freshly admitted root shows `has_children: true` and agents seem to be doing something other
than the fix. The dashboard shows the root's stage (Triage, Ready to fix, Held, Needs you) and a chip for its triage
child.

With `propose`, the match waits in Triage for a person before anything is queued. No agent is handed anything for
it, so a supervisor pool sits idle however many issues come in. The dashboard's rule form calls the two modes **Review
imports myself** (`propose`) and **Let agents triage** (`admit`), and a new rule has neither until you choose.

Importing everything for review is the intended first run: a `propose` rule with no filter reads every open issue into
Triage, where each waits for a person. `kbl-ingest check` does not warn about an open filter under `propose`; under
`admit` it does, since every open issue would go to agents. The dashboard's Add sources form leads with **Import all
open issues for review** (this rule), then **Only issues with a label** and **Let agents triage everything**
(`admit`), and its **Add and import** button saves the sources and resumes them at once; **Add, paused** saves them
without reading anything. Select issues in Triage and press **Let agents triage** to queue triage and augment for
them, or **Ready to fix** to accept them as specified. Both act only on the person's say, and an issue from an author
without write access is never queued for agents in bulk (see below).

A source with no imports says why on the Sources page: paused, no worker has read, the last read failed (with its HTTP
status), or its rule's filter matched nothing (naming the filter). The page uses what the tracker reports: the
gateway's last read time is per vendor, not per repository, and when it reports none the page says so.

Changing a rule from `propose` to `admit` affects issues imported from then on; it re-reads nothing. Saving such a
rule in the dashboard offers "Also queue triage for N issues already waiting?" with the same backfill. For the issues
already waiting, Home's Why nothing is moving also offers **Queue triage for existing issues** for the shown project
(`POST /v1/work/admission/preview` and `/backfill`). It lists the project's imported roots that wait in Triage with
no children, then gives each the triage and augment items `admit` would have, with the same ids (`<root>-t`,
`<root>-a`). Each root is checked again when written, so one a person accepted, rejected or closed since the preview
is skipped and their decision stands, and a retry creates nothing twice. The answer lists what was created, skipped
and failed. **Let agents triage** on a Triage selection sends the chosen roots in that same call, one call per project
and at most 200 roots each (a longer selection is sent in several calls). The offer after a rule change repeats the
preview and backfill for up to 10 rounds, so one press reaches 2,000 issues. A root an outside author opened is skipped with `outside_author`, so a bulk queue never puts
an outside author's text in front of an agent.

With `admit` and `"triage": "skip"`, a match is imported already accepted and ready to fix, with no triage or augment
item. Use it for issues that are already well specified, such as a curated milestone or an `agent-ok` label a person
applies after writing the acceptance. The dashboard shows such a root as Ready to fix with "triage skipped by rule
<name>", and `kbl-ingest check` says the rule "admits straight to ready". Skipping also skips augment, so nothing adds
missing context before the fix; an agent that needs it asks a question. `skip` is refused with `propose`, since a
proposed match waits for a person. The default is `"triage": "run"`.

```json
{ "name": "curated", "repo": "GetFelix/felix", "milestone": "0.8", "mode": "admit", "triage": "skip" }
```

On GitHub, whatever the mode, an issue whose author has no write access to the repo is only proposed: no agent
reads it until a person accepts it, since anyone can open an issue on a public repo. Set `"outside_authors": "admit"`
on a rule to turn this off, for example on a private repo. Ingest reads each author's permission once per worker run,
which the token's read access to the repo covers ([outside authors](work-tracker.md#outside-authors)).

From format 53 ingest also records where merged work was deployed, from the repo's GitHub deployments. It watches
up to 8 environments, production ones first, and never a transient (per-pull-request preview) environment. To watch
only some, name them on the repo's rule: `"deploy_environments": ["production", "staging"]`. With more than one rule
for a repo, every one of them must set it, or all environments are watched. The token needs read access to
deployments.

The file is plain JSON, which has no comments, so the fields are explained in
[the reference](work-tracker.md#running-the-ingest-worker). The starter holds
no secrets: it names the environment variables that will.

## 2. Create the credentials

Ingest needs one token for the tracker and one for the source. Put them in the
environment variables the config names.

```bash
export KBL_INGEST_TOKEN=...   # the tracker's ingest token
export GITHUB_TOKEN=...       # or JIRA_API_TOKEN
```

What the source credential needs:

| Source | Always | Only when a rule sets it |
|---|---|---|
| GitHub | Read access to issues and pull requests on each rule's `repo` | `open_prerequisites`: issues write on that repo. Drafting an agent's pull request after its issue is dropped: pull requests write. Re-running a failed check on the [flake list](work-tracker.md#known-flaky-checks): Actions write (the `actions: write` App permission). The job log a [failed check](work-tracker.md#failed-checks-become-fix-work) reports: Actions read; without it the check's own output is used. The [default branch's](work-tracker.md#a-red-default-branch-becomes-fix-work) checks: Contents read, Checks read and Commit statuses read (most of which reading pull requests already needs); without them no `main_status` is written. A [call graph](#code-index-for-the-call-graph) for a repo whose code a feature reads, or whose architecture files ingest reads: Contents read on that repo, which reads the `kbl-index` branch; without it the repo's index shows `not_found`. The [architecture map](architecture.md#where-the-map-reads-them) for each rule's repo: Contents read on it, to list and read `architecture/` at the default branch's head; without it the map has nothing for that repo. A request's own [structural changes](work-tracker.md#structural-changes): Contents read, to list and read `architecture/` at the request's head and merge base; without it the request's structure stays unknown, which holds its merge. Copying a [feature's](design/feature-spaces.md#upstream) spec and reading its marked comments: Contents read on the spec's repo, and issues and collaborators read on the feature's; without them the feature gets no copy and no proposals. Telling the feature's issue about each committed ruling: issues write on the feature's repo; without it the comment is refused and the feature shows a failed write-back its owner can retry once the permission is given, and the ruling stands. Merging the requests [auto-merge](work-tracker.md#auto-merge) says are due, when `merge_due` is set: pull requests write and Contents write on that repo; without them GitHub refuses the merge, ingest logs it, and a person merges. Ingest reads 50 features a poll and goes on from the last one on the next poll, so a source with more waits a few polls, not forever |
| Jira | Browse projects on each rule's project | `comment`: add comments. `link_pr`: link issues. `transition_on_pr` or `transition_on_merge`: transition issues |
| Azure DevOps | Work Items (Read) on each rule's project | `comment`, `link_pr`, `transition_on_pr` or `transition_on_merge`: Work Items (Read & write) |
| GitLab | A token with `read_api` and a role in each rule's project | `comment`, `transition_on_pr`, `transition_on_merge`: the `api` scope and the Reporter role or higher. `open_prerequisites`: `api` and Guest or higher |

A fine-grained GitHub token or a GitHub App installation must be granted each
repository the rules name. An App may also hold Contents write, for
[saving an artifact as a pull request](design/spec-editor.md#saving-as-a-pull-request): ingest's own installation
tokens ask only for what ingest uses, Contents read among them, so that write is in a person's token alone. For an App, see
[the credential options](work-tracker.md#running-the-ingest-worker); for Jira
OAuth, the token needs the `read:me` scope so ingest can tell its own comments
from others.

### Commands in issue comments

On a feature's upstream issue, ingest reads the first line of each comment for two commands. `/decide <proposal>
<digest>` asks the tracker to commit a proposal and `/kbl-link <code>` proves which upstream login belongs to which
KBL person. Ingest does not judge either: it relays the comment's id, author, times and whether it was edited, and
the tracker decides. It relays the author's numeric account id too, and drops a `/decide` from any account that is
not mapped before it counts. It relays at most 5 commands per feature and 20 per poll, and `/kbl-link` only from a
login that has a code waiting. It keeps a watermark per feature (`commands_read`): the id of the newest comment such that it and every older one
reached a final outcome. Ids rise with creation, so editing old comments moves nothing, and a flood of comments slows
a poll without ever freezing it. A feature that is up to date makes at most 12 comment requests a poll (about 1000 comments past the watermark); one that is behind makes at most 70, a batch it held last poll to drop and a new batch of about 30 pages, which keeps up with 10 new comments a second at one poll in five minutes. A poll makes at most 300 comment requests across all features, the proposals' listings included, charged per request: a read stops when its share runs out and the watermark moves only to what was read, and a feature the budget does not reach waits for the next poll, in rotation. That is `300 x polls per hour` requests an hour at most: 3600 at the default 300 seconds, 18000 at the 60 second minimum, which is more than a GitHub token's 5000, so at the minimum the worker's request budget (`budget_per_hour`) stretches the gap between polls to fit. Each read of a long thread also re-reads its last page after the first page and every 10 more, to check that no comment was deleted while the pages were fetched; if one was, ingest relays what it read and moves the watermark only to the last passing check, and takes a fresh baseline once if nothing had passed. Only a final outcome moves the watermark: a
ruling, a note saying why not, a command already handled, a login mapped, or a comment with no command in it. A
transport error, a feature at its cap, a source closed to the worker, a missing org log or a lost reply holds it at
that comment and the command is tried again next poll. A comment from an account the listing did not know waits one poll for a newer listing and is then dropped, so a mapping made while a poll ran does not lose its first command. A held `/decide` also holds later ones on the same proposal, so rulings land in comment order; other proposals go on. An org admin who vouches for an account must give its numeric id, which `gh api
users/<login> --jq .id` prints; a login alone is refused. A tracker with no org log answers `needs_org_log`, and then `/decide` does nothing. Setup is in
[the work tracker guide](work-tracker.md#running-the-ingest-worker).

Commands are opt-in: set `"decide_commands": true` in `ingest.json` to read `/decide` and `/kbl-link` comments. Left unset
(the default), ingest reads no command at all and relays none; feature proposals still sync.

### Merging what auto-merge says is due

Ingest merges nothing unless `"merge_due": true` is set in `ingest.json`. A person still turns
[auto-merge](work-tracker.md#auto-merge) on per repo in the tracker; this setting is the deployment's own consent, so
neither alone merges anything. With both, each poll ingest takes up to 3 roots the tracker lists as due, writes
`auto_merge_started` for the request and head, and only once the tracker took it asks GitHub to squash-merge that exact
head. A head that moved since (GitHub answers 409), a request GitHub will not merge (405 or 422: branch protection, a
conflict, a draft) and a credential that may not merge (403 or 404) are logged, and the request stays open. While the
root is still due on that head the merge is asked again on the next poll; a push makes the new head due only once its
own checks and review make it `merge_ready`.

### Incidents from PagerDuty

Ingest can read incidents from PagerDuty and write them as [incidents](work-tracker.md#incidents), so a person can
name the merged roots that caused one. Add a `pagerduty` block to `ingest.json`:

```json
"pagerduty": {
  "token_env": "PAGERDUTY_TOKEN",
  "services": [
    { "service_id": "P1ABCDE", "env": "production", "repos": ["github:GetFelix/felix"] }
  ]
}
```

- **The key** is a PagerDuty REST API key that can read incidents and nothing else, in the variable `token_env`
  names or the file `token_file` names (exactly one). Ingest only lists incidents: it never creates, acknowledges or
  resolves one, and never pages anyone.
- **`services`** maps each PagerDuty service to the environment its incidents happen in (the same name its deploys
  use) and the repos, as `source:owner/name`, whose merges may cause them, 1 to 8. Only mapped services are asked
  for; an incident of any other service is never read.
- **Each poll** lists the mapped services' incidents created in the last `lookback_days` (default 7, up to 90), at
  most `incident_reads_per_poll` pages of 100 (default 5, up to 20), and writes the ones this run has not written as
  they stand: a new incident, or one whose resolution moved. A refusal or a 429 from PagerDuty is logged and the rest
  of the poll goes on; the next poll reads again. These requests are not counted in the source's request budget.
- **Titles** stay off the log unless `"keep_titles": true`: an incident's title can name a customer. Kept, a title
  is cut to 200 bytes and redacted like a note. The id, start, resolution, environment and link always go on.
- `api` defaults to `https://api.pagerduty.com`; set it for an EU account (`https://api.eu.pagerduty.com`).

### Code index for the call graph

A feature's call-graph edges come from a file the repo's own CI writes, never from ingest or an agent
([design](design/spec-editor.md#call-graph)). For each push to the default branch a job indexes the code with a SCIP
indexer, turns the index into a `kbl-callgraph/1` file with `kbl-tool code-index`, and commits it to the branch
`kbl-index` as `index/<commit>.json`. Ingest reads that file for the default branch's head, only from that branch,
with Contents read, and only for a repo an open feature names as its own or links code in, or one whose
`architecture/` files it reads, so the tracker can count the repo's [drift](architecture.md#drift); that read is one
repo a poll. A file still missing is
asked for again at the same head for a few polls, so a job that takes some minutes is fine; one that never runs shows
`not_found` on the feature's Artifacts tab and adds no edges.

The file is at most 16 MiB, 500,000 symbols and 2,000,000 calls, uncompressed. `kbl-tool code-index` refuses a SCIP
file over 512 MiB and writes nothing past the limits, so a job that fails there needs a smaller index, not a retry.
This example is for a Rust repo with rust-analyzer; any SCIP indexer works the same way:

```yaml
# .github/workflows/kbl-index.yml
name: kbl index
on:
  push:
    branches: [main]   # the default branch
permissions:
  contents: write      # this job pushes to kbl-index; ingest itself needs only read
concurrency:
  group: kbl-index
  cancel-in-progress: false
jobs:
  index:
    runs-on: ubuntu-latest
    env:
      KBL_TAG: vX.Y.Z                         # a release whose kbl-tool has code-index
      KBL_TARGET: x86_64-unknown-linux-gnu
    steps:
      - uses: actions/checkout@v4
      - run: rustup component add rust-analyzer
      - run: rust-analyzer scip .             # writes index.scip
      - name: Get kbl-tool
        run: |
          base=https://github.com/GetFelix/KBL/releases/download/$KBL_TAG
          curl -fLO "$base/kbl-$KBL_TAG-$KBL_TARGET.tar.gz" -O "$base/SHA256SUMS"
          grep "kbl-$KBL_TAG-$KBL_TARGET.tar.gz" SHA256SUMS | sha256sum -c
          tar -xzf "kbl-$KBL_TAG-$KBL_TARGET.tar.gz"
      - name: Write the call graph
        run: |
          mkdir -p "$RUNNER_TEMP/out"
          "kbl-$KBL_TAG-$KBL_TARGET/kbl-tool" code-index --scip index.scip \
            --commit "$GITHUB_SHA" --out "$RUNNER_TEMP/out/$GITHUB_SHA.json"
      - name: Commit it to kbl-index
        run: |
          git config user.name "kbl-index"
          git config user.email "kbl-index@users.noreply.github.com"
          if git fetch --depth 1 origin kbl-index; then
            git worktree add "$RUNNER_TEMP/index" FETCH_HEAD
          else
            git worktree add --orphan -b kbl-index "$RUNNER_TEMP/index"
          fi
          cd "$RUNNER_TEMP/index"
          # Ingest reads only the head's file, so the branch keeps the newest.
          git rm -rq --ignore-unmatch index
          mkdir -p index
          cp "$RUNNER_TEMP/out/$GITHUB_SHA.json" index/
          git add index
          git commit -qm "Call graph of $GITHUB_SHA"
          git push origin HEAD:kbl-index
```

`kbl-tool code-index` prints how many symbols and calls it wrote, how many symbols it skipped (over 256 bytes, or in
a file whose path is not plain) and how many repeated definitions it ignored, and checks the file it wrote with the
same function ingest and the tracker use. To check the edges ingest recorded for a feature, run
`kbl-tool code-edges --index <file> --links <links.json>` on the same file and the feature's links: it prints the
same `code_analysis_read`.

## 3. Check it

```bash
kbl-ingest check --config ingest.json
```

`check` reads only. It never creates, changes or comments on anything, in the
tracker or upstream: the connection to the source refuses any request that is
not a GET, and the tracker is called only to list its roots and read ingest's
saved state. (An App or Entra credential still mints its token, which is how
it is tested.) The one exception is Azure DevOps, which takes a work item query
as a POST: `check` lets through exactly that query endpoint, with a `SELECT`
query as its only body, and refuses every other request. Run it as often as you
like, and again after every config change.

It does four things:

1. **Validates the config** with the same parser the worker uses, so an unknown
   key, a rule with no `repo`, two rules with one name, a Jira rule with no
   `jql`, or conflicting sign-in settings is an error with the worker's own
   message.
2. **Tests the credentials.** It names each environment variable and file, says
   whether it is set and readable, and then asks the source who the credential
   is. Secret values are never printed. For GitLab it also reports the token's
   scopes and expiry (GitLab 15.5 or later), and an expired or soon-to-expire
   token is flagged.
3. **Reports permissions per rule.** For each repository or project it says
   whether the credential can read it and whether it holds the write access the
   rule's options need. A missing read, or a missing write that an option
   needs, is an error. Pull request write on GitHub is only a warning, since it
   is used only to draft a pull request after its issue is dropped, and a
   credential whose rights GitHub does not report is a warning too.
   For Azure DevOps, a project read and, where a rule writes back, the work item
   edit right from the permission service; a personal access token's own scopes
   are not visible to the API, so when the service will not say, `check` warns.
   For GitLab, the project read, the token's `api` scope where a rule writes
   back, and the token's role in the project (Reporter for comments and
   transitions).
4. **Dry-runs the first poll.** It lists the open issues in the rules'
   repositories and gives each to the first rule that matches, as the worker
   does, then applies each rule's `cap` to the roots the tracker already has. For each rule it shows what would be
   imported, what would wait over the cap, and what is already imported.

```text
ok    config: ingest.json parses: 1 rule(s) for github
ok    tracker: KBL_INGEST_TOKEN is set
ok    github: GITHUB_TOKEN is set
ok    github: the credential signs in as octocat
ok    repo GetFelix/felix: the credential can read it
warn  rule agent-ok: no pull requests: write on GetFelix/felix: when an issue is dropped upstream, ingest cannot make the agent's open pull request a draft
ok    tracker: http://127.0.0.1:8790 answers the ingest token (0 imported root(s))

Dry run (nothing is written): what the first poll would do

rule agent-ok (GetFelix/felix, admit, cap 5, 0 open now): 5 to import, 2 over the cap, 0 already imported
  import GetFelix/felix#812 (tier 2, work in GetFelix/felix) Reads miss a fresh write
  ...
  waits GetFelix/felix#830 Compaction stalls

14 open issue(s) match no rule.

No errors.
```

The exit status is 0 when there are no errors and 1 otherwise, so it can gate a
deploy. `--json` prints the same report as one JSON object (`ok`, `findings`
with `level`, `scope` and `message`, `rules` with every issue listed, and
`unmatched`).

### What the dry run does not show

- It lists as a first poll does: open issues only, and a GitHub repository is
  read in full up to the worker's page limit. A large repository costs the same
  requests as the worker's first poll.
- It leaves out the issues ingest itself opened for prerequisites, as the
  worker does, and shows no comments, links or pull requests.
- If ingest has run before, issues it already imported (from this source only)
  are counted as already imported, not listed again. If the tracker's roots
  cannot be read, `check` warns and treats every issue as new.

## 4. Run ingest

```bash
kbl-ingest --config ingest.json --once   # one poll, then exit
kbl-ingest --config ingest.json          # keep polling
```

`--once` is a good first run: the roots appear in the dashboard's Triage or
Ready columns. If the result is not what `check` showed, run `check` again with
`--json` and compare.

### Request budget

Every vendor has an hourly API limit that all of a credential's users share:
5,000 requests an hour for a GitHub token or App installation, for example.
Ingest spends only part of it, so a worker cannot use up a limit that `gh`, CI
and other people's tools need.

- **`budget_share`** (default `0.5`) is the part of the vendor's reported hourly
  limit this worker may spend. **`budget_per_hour`** sets a number instead.
  GitHub and GitLab report their limit in response headers; for Jira and Azure
  DevOps, which do not, the worker assumes 5,000 an hour unless
  `budget_per_hour` is set. Set it there to what your site allows.
- Token requests count too: a GitHub App's installation-token mint and
  installation lookup, and an Azure DevOps Entra sign-in, are charged to the
  same budget and wait when the vendor has asked for a pause.
- A fifth of the budget is kept back for write-backs and checks. Polling and
  the reconcile pass cannot spend it. When the rest runs low the next poll waits.
  A third of the kept-back part is the wake share: a webhook delivery may start
  a poll ahead of its interval only while that share can pay for one, and it
  never touches what write-backs keep. A delivery that finds the share spent
  waits for the interval.
- A worker that serves a connection takes its budget from the tracker, not from
  these settings: the pool's hourly budget (`PUT /v1/org/budgets/{pool}`) times
  the sources the worker holds leases on over the sources the pool serves, and
  the pool's kept-back and wake numbers in place of the fifth and the third.
  The share moves when leases do. A pool with no budget set falls back to the
  settings above.
- **`poll_seconds`** (default 300) is a minimum, and never below 60: a smaller
  value polls every 60 seconds and logs a warning at start. A webhook still
  wakes a poll sooner. When a poll reads more than
  the budget affords at that rate, the gap grows to fit, and the worker logs
  the gap and the budget left after each poll.
- **`reconcile_hours`** (default 24) is how long one pass over every open
  imported issue takes. Each poll re-reads its share of them instead of all of
  them every few polls.
- When a vendor says to wait (GitHub's `403` secondary limit or `429`,
  `Retry-After` and `X-RateLimit-*` on GitHub, Jira, Azure DevOps and GitLab),
  the worker sends no request to it until the wait is over, capped at an hour.
  A worker that serves a connection also tells the tracker, which holds the
  wait for the whole budget pool: every worker in the pool stops, within about
  ten seconds, even those the vendor has not yet refused.

Guidance by vendor:

| Vendor | Limit ingest sees | What to set |
| --- | --- | --- |
| GitHub | `X-RateLimit-*` headers (5,000 an hour for a token or App installation) | `budget_share` 0.5 on a personal token, since GitHub counts per account and your own `gh` use shares it; up to 0.9 for a bot account or App |
| GitLab | `RateLimit-*` headers | `budget_share` 0.5 on a personal token; up to 0.9 for a bot or group token |
| Jira Cloud | No hourly count; it answers 429 with `Retry-After` when it throttles | `budget_per_hour` if your site is throttled below 5,000 an hour |
| Azure DevOps | No hourly count; it delays or answers 429 when a user's usage is high | `budget_per_hour` if your organization is throttled below 5,000 an hour |

**A config with `reconcile_every` is refused.** Replace it with
`reconcile_hours`; the error prints a starting value from your `poll_seconds`.

**Use a separate token for ingest.** A limit belongs to the credential, so a
personal token shared with ingest also pays for your own `gh` and CI calls. A
worker run locally with a personal token that polled every minute over many
imported roots has used a whole account's hour three times. Give ingest its own
token, or a GitHub App, and keep the budget at the default.

`kbl-ingest check` prints the vendor's remaining requests, what this worker may
spend, and the requests an hour the config is projected to need (an estimate
from the repos, the open imported roots and the intervals). It warns when the
projection is over budget.

This is each worker's own budget. Splitting one limit between several workers
is not done yet: set `budget_per_hour` on each so they sum to your share.

### Running more than one worker

Set `"group"` under `"tracker"` to the worker group an org admin named in a
`connection_set`. The worker then holds the config route open on its own task
and takes the connection's sources by lease: it polls and writes back only to
the sources it holds. Each lease runs for 90 s and the worker renews all of
them every 30 s. If no renew has succeeded for 60 s, it makes no upstream call
until one does, and cancels any request still running, so a worker cut off from
the tracker stops before another can take its sources. Time the machine spends
asleep counts. A lease is free to take 30 s after it expires, so the trackers'
clocks must agree within 30 s. When the worker stops, it releases its leases.

A repo in the worker's rules that the connection does not name is not polled:
the worker prints a warning naming it when the config arrives. Names match the
way the vendor compares them, so `Owner/Repo` and `owner/repo` are one GitHub,
GitLab or Azure DevOps repo; Jira project keys must match exactly.

Leave `"group"` unset, or name a group no connection uses, and the worker polls
every configured repo as before.

Each worker still keeps one state per adapter in this release, so run one
worker per connection until per-source state ships.

### Rules from the tracker

A worker with a `"group"` and no `"rules"` in its file is tracker-managed: it
takes each source's rules from the config route, which the team edits through
the `/v1/teams/{team}/sources` routes ([work-tracker.md](work-tracker.md)). The
worker checks them as it would `ingest.json`, leaves out a source whose rules
it cannot run (and says why), and rebuilds its adapter between polls when they
change, so a rule edit, a new source, a pause or a removal needs no restart. A
paused or removed source also leaves the connection's sources at once, so the
lease fence stops its reads before the next repo.

```json
{
  "tracker": { "url": "https://kbl.example", "token_env": "KBL_INGEST_TOKEN", "group": "gh-main" },
  "github": { "token_env": "GITHUB_TOKEN" },
  "secrets_dir": "/run/secrets/kbl",
  "allowed_secrets": ["gh-main-token"]
}
```

A connection's secret is a reference, `none` or `file:<name>`. With
`file:<name>` the worker reads the vendor's credential from
`<secrets_dir>/<name>` in place of the file its own config names (a token
file, a GitHub App's private key, a Jira OAuth token, an Azure DevOps PAT or
Entra client secret, a GitLab token), and only if `allowed_secrets` lists the
name; otherwise it refuses the whole config and keeps the last good one. With
`none` it uses the credential in its own file.

### A token pasted in the dashboard

A connection's secret can also be `sealed:<connection>`: a token or a GitHub
App's private key that an org admin pasted under Settings > Sources >
Connections > Set access. The page seals it in the browser to the public keys
registered for the connection's worker group, so the tracker stores only a
sealed copy it cannot open, and the worker fetches it from
`GET /v1/ingest/secrets/{name}` and opens it with its own key.

Give the worker a key file and register its public key:

```bash
kbl-ingest key --file /etc/kbl/ingest-worker.key
```

The command makes the key (mode 600) when the file is missing and prints a
line `kbl-ingest-key <id> <public key>`. Paste that line under Set access
(Register key), or `POST /v1/teams/{team}/worker-keys/{group}` with
`{"key": "<the line>"}` (the public key alone is taken too). Then name the file
in the worker's config:

```json
{
  "tracker": { "url": "https://kbl.example", "token_env": "KBL_INGEST_TOKEN", "group": "gh-main" },
  "key_file": "/etc/kbl/ingest-worker.key"
}
```

The worker refuses a key file that group or others can read. It writes the
opened secret to a directory of its own under `KBL_INGEST_RUNTIME_DIR` (else
the system temporary directory), mode 700, one file per version at mode 600,
keeps the last two and removes the directory when it stops. A new paste
reaches running workers at their next config call, with no restart.

A group may have several keys, so a second worker gives the connection
failover. List the other workers' fingerprints in each worker's config, once
you have compared them with what `kbl-ingest key` printed there:

```json
{ "trusted_keys": ["1f2e 3d4c 5b6a 7988 0011 2233 4455 6677"] }
```

A key added later cannot open a secret pasted before it, so a worker that holds
a key the secret is already sealed to seals it again to the group's keys, with
no paste. It does so only when every one of those keys is its own or listed in
`trusted_keys`, so a tracker that adds a key of its own gets nothing. Otherwise
Set access names the missing fingerprints and shows "sealed to 1 of 2 worker
keys". Retiring a key is refused while no other active key can open a secret;
once it is retired, a worker seals the secret again without it.

A key that leaked can open every secret ever sealed to it, so sealing again
does not help. Retire it with "Lost or leaked: retire now" (`?force=true`),
rotate at the vendor each secret the confirm lists, and paste the new values.
Those connections show "Needs attention" until then. The paste dialog also
takes the day a credential expires and warns two weeks before it.

A worker that cannot poll says why in its heartbeat and takes no sources until
it can, and the Sources page names the problem:

| Problem | Meaning |
|---|---|
| `no_credential` | The connection has no secret and the worker's file names no credential. Paste one under Set access. |
| `no_worker_key` | The secret is sealed but the worker has no `key_file`. |
| `not_a_recipient` | The secret was sealed to other keys. Register this worker's key; a worker that can open the secret seals it again, or paste it again. |
| `secret_unreadable` | The sealed copy could not be fetched or opened. The worker's log says which. |

A team admin can ask for a check of a source from the dashboard, with its saved
rules or a draft. The config route hands it to the worker holding the source
(or, for a paused one, to the worker that would), which runs `kbl-ingest
check`'s checks and dry run for those rules behind the same read-only
transport, apart from its poll loop, and writes the report back with
`PUT /v1/ingest/checks/{id}`. A report holds the findings and, per rule, up to
10 of the issues it would import with the totals.

A worker whose file still has `rules` says so on each config call. The tracker
answers it `409` with `config_conflict` once its team has connected sources,
and the worker polls nothing until the rules are taken out of the file.

## Quick start

The development stack's [quick start](../README.md#quick-start) can run ingest
for you. Name the GitHub repositories when you start it:

```bash
KBL_INGEST_REPOS=OWNER/NAME,OWNER/OTHER dev/quickstart.sh
```

`dev/quickstart-ingest.mjs` saves one rule per repository. By default it takes
every open issue (`KBL_INGEST_LABELS` is empty, so no label filter) in `propose`
mode, so each issue waits in Triage for you and nothing is queued for agents.
Each rule has `"cap": 500` (`KBL_INGEST_CAP` sets it): ingest counts a rule's open roots and leaves matches over it upstream until roots close, which bounds Triage on a large repository. Set `KBL_INGEST_LABELS=a,b` to take only issues carrying every label listed, and
`KBL_INGEST_MODE=admit` to queue triage for agents as issues arrive. The worker's
file is `dev/state/ingest-quickstart.json`. The GitHub
token is `GITHUB_TOKEN`, else `gh auth token`; it is written to
`dev/state/github-token` with mode 600 and never printed. The ingest container
runs from the tracker's image, as the Helm chart does: with a token it runs
`kbl-ingest check`, then polls. `dev/logs.sh ingest` shows its output. Without
a token the worker still runs, with a key in `dev/state/ingest-worker.key`
registered for the `quickstart` group, and waits: paste a token under Settings
> Sources > Connections > quickstart > Set access and it starts polling with
no restart.

To run the worker on the host instead, with the filters below, start the stack
without `KBL_INGEST_REPOS` (two workers would poll the same repositories), then:

```bash
cargo build --release -p kbl-ingest
node dev/ingest.mjs --repo OWNER/NAME --token-file ~/.github-token --label agent-ok
```

`dev/ingest.mjs` writes `dev/state/ingest.json` for that repository and label,
runs `kbl-ingest check` against the tracker, and then runs the worker on your
machine until you press Ctrl-C. Without `--token-file` it reads `GITHUB_TOKEN`.
`--check-only` stops after the check and `--once` polls once.

## When something fails

| You see | Likely cause |
|---|---|
| `GITHUB_TOKEN is not set or is empty` | The variable is not exported in the shell that runs `check`. |
| `GitHub rejected the credential (401)` | The token is wrong, expired or revoked. |
| `not found, or the credential cannot see it` | GitHub answers 404 for a repository that does not exist and one the token cannot see. Grant the token that repository. |
| `issues: write ... which the credential lacks` | A rule sets `open_prerequisites` and the token has read access only. |
| `own_logins` is empty; the App's login ... is used | An App installation token has no user, so ingest read the App's own login (`<slug>[bot]`) from GitHub. Nothing to do. |
| `own_logins` is empty and GitHub did not name the App | List the App's bot login, such as `kbl[bot]`, so ingest skips its own comments. |
| `the credential's own login is unknown` (an error) | A feature has an upstream issue, so ingest would comment on it, but it cannot tell its own earlier comment from someone else's and so posts nothing. Set `own_logins` to the App's bot login. |
| `Jira refused the credential` | Wrong email or token, or an OAuth token without `read:me`. |
| `GitLab rejected the token (401)` | The token is wrong, expired or revoked. |
| `the token lacks the api scope` | A GitLab rule comments, transitions or opens prerequisites. Give the token `api`, not only `read_api`. |
| `the credential may not edit work items` | An Azure DevOps rule writes back. Grant the credential Work Items (Read & write) on the project. |
| `the source answered 400 listing its issues` | For Jira, the project's JQL is one Jira rejects. Run it in Jira's issue search. |

## Changing a rule

Edit the rules and restart ingest. A rule that is new, or whose selector changed (repo or project, labels, milestone, assignee, type, JQL or saved query), makes its repo or project read in full on the next poll, so issues that already match the new rule and are older than the saved cursor are imported (up to the rule's cap). Rules you did not touch keep their cursor. Rules edited in the same restart that first runs this version are recorded as they are and not re-read; restart once on the old rules first, or clear the saved state. Changing only options such as `cap`, `mode` or `comment` re-reads nothing. A `label_needs` that is new or changed for a rule also reads its repo in full, and each issue the rule already imported is mapped again on that poll, so the needs reach existing issues and not only ones whose labels change next. Writing the same set again is a no-op, so a restart or a repeated poll adds nothing. Removing a mapping removes no need already set.
