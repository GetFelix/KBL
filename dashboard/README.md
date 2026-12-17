# Dashboard

The KBL (Kanban By Log) dashboard in the browser. It reads `work.events` through
[felix-gateway](https://github.com/GetFelix/felix-gateway), folds it with the `core` crate compiled to
WebAssembly, and lists every item grouped by stage, with a detail panel, search and a command palette. The
Blocked view (sidebar, palette or `?view=blocked`) lists only the items a link holds back, each with what it waits on
and, when that blocker is in a different repo or source, where it lives
([links across repos](../docs/work-tracker.md#links-across-repos-and-sources)). The page
is plain TypeScript built with Vite. The fold already holds the state, so there is no UI framework; a small store
in `src/state.ts` holds only what the view adds (selection, search, open dialogs).

The page opens on **Home**, the place to start a session. A flow strip shows each stage with its count and how
old its oldest item is against that stage's p50 and p85; the slowest stage (the one the footer names on All work)
glows, and a stage opens All work filtered to it. Under it, **Why nothing is moving** walks the chain from source to
worker in order: sync (each source's last sync, or the error, never "zero issues" for a source that failed), admission
(imported work waiting in triage or proposals; with nothing queued it reads "93 issues waiting for your review; 0 tasks
ready", and for a chosen project offers **Queue triage for existing issues**, which previews the waiting issues and
gives each the triage and augment items `admit` would have, then lists what was created, skipped and failed), ready (queued work held by a decision, a dependency, or a time or
resource block), match, start, and progress. The first row that fails is the explanation, said on top, and the rows
after it read "Not looked at" until it is fixed, so nobody starts agents for an admission problem. Each count opens
its items. Match is the tracker's own answer (`GET /v1/work/eligibility`, read every 30 seconds while Home shows):
for each agent that asked for work, the first constraint that left it nothing, from the tests claims run, so the
page runs no scheduler of its own. Start tells paused claims, no running worker and an offline supervisor apart; a
pool at its cap or failing to launch is not in the log, and the row says so and names `kbl-mcp supervise status`.
Progress flags a hold with no progress for 30 minutes while its process is alive: a heartbeat is not progress. A
signal the page lacks (signed out, an older tracker) is named as missing, not guessed. Signed in, "Needs you" lists the five oldest items that wait on
you with their one-click actions and a link to the rest. A question shows its recorded text and options with
the default marked (nothing is picked for you), and a free-text field; a digit key or Enter on a focused option
sends the answer through the same route as Needs you. If the tracker refuses it or cannot be reached, the row stays
and says why. With nothing waiting it says you're clear and names the review or
merge most likely to want you next. Signed out it shows what waits on any person (p50 and p85), the review load
and a Sign in button. "Agents now" lists each worker and hand-started holder with what it holds and its last sign
of life, with Steer and Stop. "Looks stuck" lists items, longest in their stage first, each with the recorded
reason: held on attempt 3 or later; held with both its time in stage and the time since the last tracker write or
heartbeat past the stage's p85 (never for a stage with too little history); marked stale by a decision or by hand
with the rework not done; or a rework item still open. A hold's flags go when the item moves stage or the hold ends,
the list shows eight until you ask for the rest, and it is hidden when empty. A quiet holder is not necessarily
stuck, and no row names an agent. Above the strip, a red main and the root blockers that hold the most work back are
named. Signed in, a "Since you were last here" block at the top lists the questions that were asked, the checks
that went red, the pull requests that merged and the items that finished since your last-seen mark, one templated
line each (`PR merged: <title>`) that links to the item. The first visit shows nothing and sets the mark; Dismiss
moves it to now (another tab's Dismiss is picked up). Marks unused for 90 days are removed, and with local storage blocked the block is not shown. The mark is kept in this browser's local storage, per gateway, room and person, and is never written to
the log, so no one else sees it. A "System" strip flags a source whose last good poll is older than three of its own poll
intervals, one that has never synced, one running over 5 minutes behind upstream, a repository a source cannot read,
and an agent token about to expire, each with a link to Sources or Workers; when all is well it is one quiet line, "All sources synced" only if every source reports its sync and lag.
The tracker log records when a root arrived, not when a poll last succeeded, so until the gateway reports sync times
and token expiry the strip shows only the unreadable repositories and says how many sources report sync times.
For specs the log does have times: signed in, the strip flags an open feature whose newest published spec commit is still not
fetched 15 minutes after the publish, with a link to the feature, and otherwise its quiet line says how many published
specs are fetched and how long ago the longest-unrefreshed one last was. The feature page says when each commit's copy was fetched.
Below it, "Aging work" plots every open item by stage against its age with the stage's own p50 and p85
lines, and "Cumulative flow" stacks the open items per stage at 24 h steps over the last 14 days; both open Metrics.
Signed in, "Feature lights" lists the features you own or hold unfinished work under that are red, each with its
light as a word and a shape, why it is red (open proposals, open questions, decisions not in the spec,
items not done, spent budget) and a link to its page; the rest collapse into a count, and a light that changes
is said once in the polite live region. Grants live in the org log, not the log the page folds, so Home asks the tracker once
(`POST /v1/work/features/mine`, at most 200 ids) which features the person owns, decides or holds work under, and
asks again when an owner, a close or the set of features changes; the lights and reasons still come from the fold.
Home never ranks people or agents and shows no busy percentage. All work, Needs you and Blocked stay in
the sidebar; `O` comes back to Home.

Two open items whose `files` context entries share a path each get a flag on their row and a "Same files"
note in the panel, with the suggested link ([Files that overlap](../docs/work-tracker.md#files-that-overlap)).

Metrics (sidebar button, `g` then `m`) shows time in each stage (p50 and p85), items done per day and
week, rework (redos, reopened, failed attempts per done item), cost per done item (per model where recorded)
and how much a person stepped in, for the last 7, 30 or 90 days, with the trust in summaries card below. The
flow numbers come from the fold's `metrics_json(now_ms, days)` over accepted records, so a refused record never
counts and an item reopened and done again counts once; trust still comes from the tracker and needs a sign-in.
Definitions are in [Flow metrics](../docs/flow-metrics.md). Nothing is per person or per agent.

Workers (sidebar button, or `Show supervisors and their workers` in the palette) shows each supervisor with the workers
it started, from the fold's `workers_json()` ([supervise](../docs/design/supervise.md#dashboard)). A row has the worker's
state (Working with an item, Idle, Finished by its own report, or Stopped), the vendor and model the supervisor recorded
at start, how long ago it started or ended, and the item it holds with the attempt and when the holder last wrote to the tracker. Under the state, a worker the supervisor vouched for in the last 3 minutes reads `process running` and one it stopped vouching for reads `no heartbeat for 7 min`; the same words follow the holder on a card, a row and the item's Now line. A worker with no heartbeat recorded, such as a hosted one, says nothing. A
person signed in to the tracker gets a Stop on each live worker and a Stop all per supervisor (and for every supervisor
when there are several), which asks first and then sends one `POST /v1/work/workers/stop` per worker, so the held item
goes back at once. Signed out, the dialog says so instead of showing the buttons. Only recorded fields are shown; the
page never guesses whether a worker is healthy.

The dialog opens on **Start agents**: the supervisors serving the shown project, from `GET /v1/work/pools`, read again
every 3 seconds while the dialog is open ([supervise](../docs/design/supervise.md#start-from-the-dashboard)). Each says
where its pool stands: **Requested** until the supervisor answers, **Acknowledged**, then `Waiting for work (0/2 live)`
when there is no ready work its project matches or `Running (2/2 live, 1 busy)`, and **Supervisor offline**, **Refused**
or **Paused** with why. **Start** records a request for the typed number of workers and **Stop pool** one for 0; a
request names only the supervisor and the count, with a new id each time, so no command leaves the browser and a
replay starts nothing. A project with no supervisor says how to run one. Home's Why nothing is moving offers
**Start agents →** on its start row when no worker runs.

Spend (sidebar button, or `Show spend` in the palette) lists what claims cost per root, reviewer tier and repo, largest
first, and a By model table with each model's unit, usage and cost. It reads the fold's `spend_json()`
([Cost and spend](../docs/work-tracker.md#cost-and-spend)). Costs are derived from the usage agents reported and the
price in effect when each report was written, never estimated here. A model with no price shows "unpriced" with its
usage, never $0. The total is a lower bound: lapsed claims and unpriced models are charged only the cost floor, and
reported usage is the agent's own word. A root links to its item.

Models with no price yet are listed in a "Waiting for a price" card at the top of Spend. It is not a Needs-you
item and blocks nothing: those models are charged the cost floor until a price is set. A person signed in to the
tracker sets one there for the unit that waits (dollars per million tokens of that kind, or per credit), which
sends `POST /v1/work/prices`; everyone else sees that a price is needed. A model whose oldest price in effect was
current more than 90 days ago (counted from the import's `as_of` day when it has one) shows a "check pricing" hint
in By model, with the age and prices on hover; `?price_age_days=N` in the address changes the 90. The hint never
blocks anything. Prices come from the fold's `spend_json()` (`prices`), so the page shows only what the log recorded.

**Models and prices** opens from a button on Spend or from the palette. It lists every model seen in recorded usage,
priced or not (never a fixed list), one table per model with a row per unit: price in effect, when it started,
source (an import and its `as_of` day, or a person), usage accrued, and any price set for later. Each model has its
price history under a "History" disclosure. A signed-in person chooses Set or Change on a row, types dollars and
optionally a UTC day (a day not yet come is sent as `effective_from_ms`; blank or past means now). Changing a price
in effect shows `old -> new` and enables Save only after a confirm checkbox; nothing replaces a price silently.
Save sends the price it showed as `expected_price` (`{"none": true}` when it showed none); if another person changed or set it first, the tracker refuses
and the page says "Price changed, review and retry." and asks for the confirm again.
A price of 0 is allowed, as in the import. A table with nothing recorded says so.

The detail panel answers "what is happening on this item" from the log alone. **Now** is one sentence: who holds it,
the attempt, how long since the last recorded activity and, while still ahead, the deadline recorded at claim time
(renewals are not recorded, so a passed deadline is never shown as a problem), or what the item waits on next (a person, another item, a PR's checks).
**Activity** lists the item's records newest first with relative times, and a step's command output sits behind a
disclosure that stays open and focused when a record redraws the panel. **Linked work** shows the upstream issue,
the PR with its checks, triage children and what blocks or is blocked. **Attempts** lists each attempt with its
outcome, the summary it handed off, its cost and a link to its first decision in the replay. The panel reads the
fold's `activity_json(item)` ([What is happening](../docs/work-tracker.md)) and has no live region, so a busy item does not
interrupt a screen reader; the relative times refresh with the log. Each time is focusable and shows its absolute
value on focus or hover, and a screen reader reads both. A record the fold refused (a `done` with a cost of its own on a
format 8 log, say) stays in Activity marked "refused" with the reason, and counts for nothing: not in Attempts, the Now line's
last tracker write or a child's answer. A held item that waits on a person reads as waiting, never as working.

**Handoff** (in the panel's fields, and above the strip under a Needs you row) shows what the item's latest finished
attempt handed off, so a merge, steer or reject can be decided without opening other tabs: the agent's last progress
note, the diff (files and `+`/`-` lines counted from the attempt's recorded edit hunks, "at least" when a hunk is stored
outside the log, "No edits logged" when there are none; the line reads "Logged edits: ..." and its title says it is not the pull request's own diff), the pull request as a link with its recorded checks and the
failing check's name, the attempt's failed steps with their commands and exit codes, and the reviewer's mark. Accurate
and Not accurate are two plain buttons, one click each (Tab and Enter or Space from the keyboard); the pressed one is
the recorded mark, and the mark goes to the attempt the block names. Every line is a record the fold accepted, read from
the wasm fold's `handoffs_json()`: a refused `done`, note, step, edit or mark is not counted, and a field with no record is
left out. No record or format is added. See [Handoff](../docs/work-tracker.md#handoff-beside-a-finished-attempt).

**Redo from here.** In the panel's Story, every decision of an attempt that can be redone has a Redo from here button
(also `R`, and Redo in the command palette). It opens a confirm that names the decision and its attempt, says a new
attempt will start from the commit recorded there, that it counts against the item's redos, and how many are left
(from the fold, `redos_left`); a note is optional, and required while the pull request has a failed check. The note is
saved first as the person's own note and the redo names it. When the redo cannot start (the item is closed, an agent
holds it, a redo already waits, none are left, two attempts are open) there is no button, and the dialog opened by `R` or
the palette says why. A redo is linked to its fork point under the Story's Redos list, with a jump to the decision.
No record or format is added: it is the `forked_from` record, sent through `/v1/work/redo`.

A person signed in to the tracker can accept, reject, set the tier of, close and answer items, one at a
time from the panel or in bulk from the marked items ([Writes](#writes)). The design, the conventions it
follows and the plan for later views are in [docs/design/dashboard-ux.md](../docs/design/dashboard-ux.md).

## Run it

You need Node 22.18 or later, Rust with the `wasm32-unknown-unknown` target, and a `wasm-bindgen` CLI at the
version in `Cargo.lock` (`npm run wasm` says which if it differs).

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version in Cargo.lock> --locked
cd dashboard
npm ci
npm run dev     # builds the WebAssembly, then starts Vite
npm test        # the fold against the golden logs, and the read-then-follow join
npm run build   # typecheck and production build into dist/
npm run check   # after build: keyboard flows and axe-core in headless Chrome (set CHROME if it is not found)
```

`npm run check` drives `dist/` against a fake gateway (`check/fixture.mjs`) and fails on a broken flow or a
serious or critical axe-core violation. It also checks landmarks, live regions, Tab order with a visible focus
indicator, and a performance budget on a 10,000-item log (`check/budget.mjs`). `npm test` holds the colour tokens to
WCAG contrast in both themes and the fold of 10,000 items to its budget. Details in
[docs/design/dashboard-ux.md](../docs/design/dashboard-ux.md#wcag-22-aa). `node check/browser.mjs <dir>` also writes screenshots to `<dir>`.

The gateway needs a scope that gives the page `subscribe` on `work.events`. `read` is a gateway feature the page
asks for in `join`, not a scope action: a `read` of a stream needs `subscribe` on it, so one grant covers both.

```toml
[scope]
field = "room"

[[scope.streams]]
alias = "events"
name = "work.events"
actions = ["subscribe"]
```

Open the page with the gateway, the scope's value and an ID token in the query string:

```
http://localhost:5173/?gateway=ws://127.0.0.1:8787/ws&room=kbl&token=<ID token>
```

`stream=<alias>` names a different alias than `events`.

The token is read once and then removed from the address with `history.replaceState`. This tab keeps the
session (gateway, room, token) in `sessionStorage` so a reload does not lose it. The first GET still carries the
token in the URL, so it reaches the dev server's access log.

Where the token goes is fixed by the link that carried it:

- A gateway is taken from the address only together with a token and room in the same link, which starts a new
  session. A link with `?gateway=` and no token keeps the gateway the tab already signed in with, so it cannot
  move a saved token to another server.
- The gateway must be `wss://`, or `ws://` for `localhost`, `127.0.0.1` or `[::1]`. Anything else (including a
  gateway with a user name or password in it) is refused and the page says so. A saved session that fails the
  same check is dropped.
- The gateway host is shown beside the connection status once the page is signed in.

Still treat a link with a token from someone else as untrusted: it signs you in to the gateway it names.

The image serves the page with a Content-Security-Policy that `kbl-csp.sh` writes at start. The page may connect to
its own origin, the gateway in the sign-in file (`KBL_SIGN_IN_FILE`, default `/run/kbl/sign-in.json`) and the origins
in `KBL_GATEWAY_ORIGINS`, space separated, such as `wss://views.example.com` for view links to another gateway. With
neither, it may connect to any `wss:` gateway and to `ws:` on this machine. A value that is not a `ws`, `wss`, `http`
or `https` origin stops the container. The Helm chart takes the list as `dashboard.gatewayOrigins`. `npm run check`
serves `dist/` under the same policy and fails on anything it blocks, and `check/csp.test.mjs` tests the script.

The image serves the Dioxus port of this page (`app/`, [dioxus-port.md](../docs/design/dioxus-port.md)) at `/`,
and this page at `/classic/` for one release, both under the same policy and calling the same `/v1` routes. An old
`/app/` link is sent to `/` with its view. The build arg `KBL_APP=0` leaves the app out and serves this page at `/`;
`dev/compose.yml` does so unless `KBL_APP=1` is set, to keep the quick start's cold build short.

An expired or rejected token (`signed_out`, `forbidden`) or an error a retry cannot fix (`trimmed`, `bad_request`,
`past_end`) stops the page with a message, and for a token it adds that a new sign-in link fixes it. A record of
a newer format than the page's fold reads stops it too: the page asks for a reload instead of skipping it ([docs/upgrades.md](../docs/upgrades.md)). `subscription_ended` (a broker failover) subscribes again at once from
the cursor. Any other failure reconnects from the cursor, which is past records the fold refused, with a growing
delay up to 30 s.

## Writes

Writes go to the tracker's person routes ([the dashboard's actions](../docs/work-tracker.md#running-the-tracker)) with your own
person token, so the page can do exactly what that token can and nothing more. Sign in (in the sidebar, the panel, the bulk
bar or the palette) asks for the token, checks it with `GET /v1/me`, and keeps it in memory for this tab only:
not in the address or local storage, so a reload asks again. The sidebar names who you are signed in as, and
Sign out there forgets the token, and every artifact draft this browser keeps. Drafts are kept in local storage, so
they survive closing the tab; on a shared device, sign out when you are done.

The page calls only `/v1/...` at its own origin, never a tracker address from the link, so serve `dist/` behind
the same host as the tracker. In development, `KBL_TRACKER_URL=http://127.0.0.1:8080 npm run dev` forwards `/v1`
to the tracker. A person token in several teams needs `&team=<team>` in the address, which picks the
`/v1/teams/<team>/` routes.

| Action | Where | Route | Undo |
| --- | --- | --- | --- |
| Accept | Triage, Proposed | `POST /v1/work/proposals/accept` | No: nothing takes an acceptance back. Asks to confirm |
| Reject | Proposed | `POST /v1/work/proposals/reject` | No. Asks to confirm |
| Set tier | Open work | `POST /v1/work/tier` | Yes, once the change is on the log and while the tier is still the one set: a new `tier_changed` back. A first tier on an item that had none cannot be undone, and the activity line says so |
| Close | Open work | `POST /v1/work/close` (`dismissed` or `completed`) | No: open children are cancelled. Asks to confirm |
| Flag for a person | Accepted, open work not already flagged | `POST /v1/work/flag` | Yes, by Unflag: nothing asks first. The item moves to Needs you with the reason "A person moved it here" and agents are not handed it |
| Unflag | Flagged work | `POST /v1/work/unflag` | Yes, by Flag, until an agent claims it. It clears only the flag: an item that also waits on a question or a failed check stays in Needs you for that. Asks to confirm when an agent released the item as a wait and no block holds it |
| Block until | Flagged work an agent released to wait on something outside, on a log at format 16 | `POST /v1/work/block`, then `POST /v1/work/unflag` | Yes, by Lift block. Takes a resource name, a date or both, and a reason that starts as the release's |
| Lift block | Open work with a block that still holds, on a log at format 16 | `POST /v1/work/lift-block` | Blocking again needs the API unless the item is released as a wait again: nothing asks first |
| Answer | An open question | `POST /v1/work/questions/answer` | No: the answer starts the resumed work. Pick an option or write an answer, not both |

Claiming is not offered: it is an agent's, and the fold refuses `claimed` from a person.

Each write shows as pending on the item and in the activity line above the work, then as written or refused. A request the tracker does not answer within 30 s is given up as failed ("it may or may not have been written"), and the rest of a bulk action still goes.
A refusal shows the tracker's reason and its code (`closed`, `not_open_question`, ...). The list itself changes
only when the record arrives on the log. `X` marks the focused item (each list row also has a checkbox for the mouse), and the
bulk bar acts on the marked items the view shows, one call per item, then clears the marks; `Esc` clears them
too. An accept starts from the item's tier, or the tier triage proposed, and sends the tier the confirm shows (none
if it showed none); a bulk accept keeps each item's own tier unless you pick one. A confirm checks each item again when you send
it, so an item someone else changed meanwhile is refused unsent, with the reason. The Needs you view
(`?view=inbox`) is an inbox: one list of everything that waits on a person, oldest first. It holds agent and triage
questions, triage proposals and review findings to accept, and items stuck for another reason (a dropped dependency,
a failed check, no budget left). Each row opens a strip under it so the common answer is one action from the list:
a question shows its text and numbered options, with the asking agent's recommendation (its question's default) named
and marked but never chosen for you: only a pressed option or typed words send, and an empty form sends nothing. A digit
key sends that option while the row has focus, or type an answer and press Enter; a proposal shows triage's reasons, what it waits on and how it would
split, with a tier field and Accept (`1`) and Reject (`2`, which asks first); a stuck item offers Unflag and Close.
An item an agent released as a wait also shows the release's reason. One waiting on something outside (a release with
`waits_on_outside`) is its own kind, **Waiting outside**, apart from the questions since there is nothing to answer,
and offers Block until first.
Above each strip a line says who owns the decision (the person it is assigned to, else "No owner: anyone in the team
may answer"), how long it has waited (`waiting_ms` on the item row, the records' own clock, so a reload says the same),
and how many open items it holds back. A wait with no owner that is older than a day is marked **overdue**, in words
and bold; nothing is chosen for it. With a project chosen, Needs you is that project's, and a line under the list
counts what waits on you in the others, with **Show all projects**.
An answered question leaves the list for **Answered** below it: who answered and what, then "Answered, waiting for a
worker" until an agent claims the item, then "Picked up by agent3, attempt 2" while that agent holds it. It goes when
the item finishes, asks again or is let go. A second tab answering the same question sends nothing once it has the
first answer, and shows "Already answered by …" with the recorded answer; if both send before either sees the other,
the tracker takes one (`not_open_question` for the other) and the row shows the recorded answer the same way. A
refused or failed answer keeps the row and what was typed in it.
The sidebar lists the kinds under Needs you with a count each, and picking one narrows the list. Accept from the list
sends the tier shown with no confirm. On a log at format 17 a proposal also has Adjust advice (`3`): two fields, what
it waits on (item ids) and the titles to split it into (one per line), saved with Enter or Cmd/Ctrl+Enter and closed
with Escape. What was typed survives live records. The edit names the answer it read, so an answer triage wrote since
is never overwritten; the row then shows the new answer to adjust again.
How long an item has waited is the log offset at which the fold saw it begin waiting for its present reason
(`waiting_at` on the item row), so the order is the same after a reload. A log whose fold lacks it falls back to
the offset the page saw when it first read the item. Flag and Unflag sit in the panel's actions and the bulk bar,
and as palette commands (`Flag the selected items for a person`, `Unflag the selected items`) for the marked
items, else the selected one. They have no key, and no confirm apart from unflagging a wait as above, because each takes the other back. A refusal such as
`no_change` (it was already so) shows in the activity line with the tracker's words. Undo (`Cmd+Z` on a Mac, `Ctrl+Z` elsewhere) still
covers tier changes only.

## How it follows the log

```mermaid
sequenceDiagram
    participant P as Page
    participant G as Gateway
    P->>G: read from 0
    G-->>P: records, next_offset
    P->>G: read from next_offset, until a page is empty
    P->>G: subscribe from next_offset
    G-->>P: subscribed, start_offset = next_offset
    G-->>P: events from next_offset on
```

A publish that lands after the last read page is already in the log when the subscribe registers, so the
subscribe delivers it as history. Nothing is missed, and nothing is read twice, because the subscribe starts
exactly where the read stopped. The page also drops any offset it has already folded, and subscribes again from
its cursor if an event arrives after a gap that `skipped_before` does not explain. The gateway has no
unsubscribe: a second `subscribe` on the stream replaces the first, and the page ignores whatever arrives
before the new `subscribed`, since that belongs to the replaced one. Records the fold does not read are counted
in the status line.

## Keys

| Key | Does |
| --- | --- |
| `Ctrl+K` (`Cmd+K` on a Mac) | Command palette: every command, plus items by id or title |
| `?` | Keyboard shortcuts |
| `/` | Search |
| `J` / `K`, `↓` / `↑` | Next and previous item (on the board, within the column) |
| `H` / `L`, `←` / `→` | Previous and next column on the board |
| `O` | Go to Home |
| `G` then `F` | Go to Features |
| `D` | On a feature page: commit a decision |
| `V` | Switch list and board; on a feature's dependency graph, the graph and its list |
| `C` | Show child work as cards, or nested under its root; on a feature page, write a comment |
| `F` | Go to the filters |
| `G` | Go to Group by |
| `Home` / `End` | First and last item; on the board, of the current column |
| `Enter` | Open the selected item in the panel |
| `Esc` | Close the panel or dialog, clear the search, or clear the selection |
| `X` | Select or unselect the focused item for a bulk action |
| `R` | Redo the open item from a decision: the one focused in the story, else the last decision of the newest attempt |
| `Ctrl+Z` (`Cmd+Z` on a Mac) | Undo the last tier change (in a text field, the field's own undo) |

Single-letter keys do nothing while you type in a field. `src/keys.ts` is the one list: the key handler, the
palette and the `?` overlay all read it. Theme and density are in the palette
only. Spend is in the palette and the sidebar. Clear filters and Save view are buttons above the work as well as palette commands, and the palette also
has one entry per filter value and per saved view.

## Views

- **Projects.** The sidebar's Project row names the scope and opens to the list: All projects, then each
  repository the log has work in with its open items, then Unassigned for work with no target anywhere above it.
  Closed it is one row, however many projects there are. An item's project is its nearest
  target up the parent chain, the same rule the tracker uses, so a child without a repo of its own goes with its
  root. Picking a project scopes every view to it: the counts, the filters' values, the groups, the search, Home,
  Features and what a bulk action acts on. A Blocked row still names a blocker in another project, which is not
  counted as this project's work. Switching projects clears the marked rows and closes the open item, and a
  feature page from the old project goes back to the list; an unsaved draft stays under its document's key. The
  scope is `project=` in the address (`project=github%3Agetfelix%2Fkbl`), kept on Home, on refresh, through Back
  and Forward and in a copied link. Saved views do not store it, so opening one keeps the scope. A link to a
  project the log has no work in says **Project unavailable** and shows nothing, rather than every project's work.
- **Board.** One column per stage, in the list's order. Each column is one `Tab` stop; the arrows or `H` `J` `K`
  `L` move inside the board. Below 720 px the columns stack. When a record moves the focused card to another
  column the focus goes with it; when one takes it out of the view, the next card in its column (else the nearest
  card, else the work list) takes the focus. Either is announced. The list does the same with its rows.
  Opening a child from its root's chip selects the root, because a nested child has no row of its own,
  so `j` and `k` carry on from where the root is. A child that needs a person keeps its own card and is
  selected itself. Checkbox labels and the announcements above name an item by its upstream reference
  (`felix#1694`), as its card heading does, and by the KBL id when it has none.
- **Filters.** Source, tier, repo and stage, each offering only values the log recorded. A value's count is what picking
  it would show under the other filters. A facet no item recorded is not shown. The bar says how many items the
  search and filters leave, with Clear filters. A select is updated in place and left alone while it has focus.
- **Group by.** The list groups by stage (the default), tier, repo, kind, milestone, label, type, area, size or assignee, or not at all. A card shows the milestone, type, area, size and what the work needs. Its pull request line says open, merged or closed, so a finished item whose request is still open never reads as merged, and a failed check stays on it with the fix opened for it (`PR #9, open, checks fail, fix r1-fc1`). An item with several labels is listed under its first label alphabetically. Each group has a
  header button with its name and count; Enter or Space folds it, and `J` and `K` skip folded groups. Folds are kept per
  view and per grouping while the page is open. The palette has a `Group by: …` entry per key and Collapse or Expand
  all groups. On the board the columns stay stages and a grouping makes swimlanes, one folding row per group; `J` and `K` walk a column through the open lanes, `H` and `L` move along a lane, and the grouping is kept in saved views. Needs you stays one list, oldest
  first, until a grouping is picked.
- **The address.** `view=all`, `view=blocked`, `view=inbox`, `layout=board`, `group=`, `q=`, `source=`, `tier=`, `repo=`,
  `stage=`, `project=` and `item=` are in the address, so a link opens the same view. A bare address opens Home; an older link
  with no `view=` but a search, filter, grouping, layout or item still opens All work, and All work alone is
  written `view=all`. An older `view=board` link still opens the board and is rewritten to `layout=board`.
- **Saved views.** Save view names the current view, layout, search, filters and grouping and puts it in the sidebar; Edit
  renames or deletes it, and a name another view has is refused. After a rename the focus is back on that view's
  Edit; after a delete, on the next saved view or Save view. Saved views and the density are kept in this
  browser's local storage, per viewer, and the page works without them when storage is blocked. Each change
  re-reads storage first and the page follows changes from other tabs, so two tabs do not drop each other's views.
- **Features.** One row per feature with its light as a word and a shape (gray, red, amber, green, or closed), the
  first reasons, the owner, and what is open. A feature page shows the conditions of the light with a tick or a
  cross, the decisions with each replaced one struck and linked to what replaced it, spec commits, proposals from
  people, agents and upstream with their source, the thread, write-back state, and the items built under it.
  Both read the wasm fold, so they work signed out, and the wasm light is the tracker's own function (the
  `format_30.lights.json` golden pins them equal). Signed in, the buttons call the person routes with your token:
  Commit decision, Supersede, Accept, Reject, Publish spec commit, Resolve, Comment, Propose a decision, Close,
  Reopen and Retry. A button that cannot act stays in the page with `aria-disabled` and the reason beside it
  (the owner or a decider commits, a reviewer comments and proposes, the owner or an admin closes and retries).
  What each may do comes from the tracker's `viewer` block and only turns a button on or off; the tracker
  checks again and its refusal text is shown. A commit whose set moved keeps what you typed and shows the
  decisions that changed. Propose a decision takes a title (120 bytes) and text (2048) and writes
  `ruling_proposed`; it commits nothing. `view=features` and `feature=<id>` are in the address.
  Signed in as a triager or above, the list has a New feature button (the tracker's `features/mine` answer
  carries `role` and `create`; anyone else is told who can). Its dialog takes the title, the source (the vendors
  of the team's connected sources, read from `GET /v1/teams/{team}/sources`), the repo (OWNER/NAME for GitHub), the owner
  (you by default), an optional upstream issue, and optional items (1 to 200) and depth (1 to 6); a created
  feature opens on its page. The page also has Link spec (a decider), Change owner (an admin) and Raise budget
  (the owner or an admin), each a small dialog that shows the tracker's refusal in place. Publish stays off with
  "Link the spec file first" until a spec is linked. Still API-only: `POST /v1/work/features/stale`, which marks
  built items stale by hand.
  The rows are read from the fold only for the Features view, the palette and a signed-in Home, and a record
  rebuilds only the lights of the features it touches, so a busy log costs Home one light per record. Text from upstream, agents and other
  people loses bidi override characters and control characters before it is shown. A record that changes a
  feature's owner or closes it makes the page ask the tracker again, so the buttons follow another person's
  change. A role change lives in the org log, which the page does not follow, so it shows on the next read.
- **Dependency graph.** A feature page has two tabs, Overview and Dependency graph (`tab=graph` in the address,
  also `gview=list`, `status=`, `blocked=1`, `critical=1` and `node=<item>`). It draws the items under the feature as
  columns left to right: an item's column is the length of the longest chain of items it waits for, so what can start
  is on the left. An arrow runs from the item that must finish first to the one that waits. A heavy outline marks the
  critical path (the longest chain of unfinished items that each wait for the one before), "holds N" says how many
  unfinished items an item keeps from starting, and a dashed arrow is a wait already satisfied. Each item shows its
  status as a glyph and a word (Ready, Held, Blocked, Done, Stale, Failed and the rest), never by colour alone. Focus
  or click an item to highlight the chain of unfinished items that must finish before it; Enter opens it. Tab visits
  the items left to right, the arrow keys move along a link or down a column, `+`, `-` and `0` zoom, and the Fit
  button fits the drawing to the box. The same data is a list grouped Ready (in the order to start them: critical
  path first, then what holds the most back), Blocked, Held, Done and Other, each blocked row saying what it waits
  for; the Graph and List buttons, or `V`, switch between them, and a screen reader can use the list from the first
  control. Filters: status, blocked only and critical path only. Over 80 items the finished ones fold into one cell
  per run with a count, and Enter on it shows them again. The layout, critical path, chains and ready order are
  computed in `kbl-core` (`core/src/graph.rs`) and read through `feature_graph_json`, so the tests and
  `check/budget.mjs` (200 items and 1000 links under 50 ms) run the code the page runs. A status change restyles
  nodes and lays nothing out again. Only today's `depends_on` links exist: derived and proposed links, the document
  layer and the code layer come with later steps of the [spec editor](../docs/design/spec-editor.md).
- **Phones.** Below 720 px the sidebar is a drawer behind the Menu button. While it is open the page behind it
  is inert under a backdrop and `Tab` stays inside it; `Esc`, the backdrop or a choice closes it.

## Files

- `src/follow.ts`: the read-then-subscribe join, written against a small `Transport` so tests can fake the gateway.
- `src/gateway.ts`: the WebSocket transport and the `join` handshake.
- `src/fold.ts`: the shape of the WebAssembly fold, and how a blocked row names its blockers.
- `src/main.ts`: starts the page, runs the gateway loop and dispatches keys.
- `src/state.ts`: the view state, its reducer and the address round-trip (`?view=`, `?layout=`, `?item=`, `?q=`, `?project=`, filters).
- `src/admission.ts`: Queue triage for existing issues: the preview and the result read, and each said in a line.
  Pure; tested in `test/admission.test.ts`.
- `src/pools.ts`: Start agents: the tracker's pool list read, each supervisor's state in words, and a request's id
  and count. Pure; tested in `test/pools.test.ts`.
- `src/moving.ts`: Why nothing is moving: the chain from source to worker diagnosed row by row, and the tracker's
  eligibility answer read. Pure; tested in `test/moving.test.ts`, one fixture per row.
- `src/projects.ts`: the project scope: the Projects list, which items, Blocked rows and features are in scope, and
  the scope in the address. Tested in `test/projects.test.ts`.
- `src/decisions.ts`: the decision inbox's facts (owner, age, overdue, what an item holds back, the recommendation), the
  answers on their way to a worker, a duplicate answer's recorded one, and what waits in other projects. Pure.
- `src/ui/inbox-extras.ts`: Answered and the other-projects line under Needs you.
- `src/writes.ts`: what each item allows, the request for each write, how the tracker's answer reads, undo,
  and the write list. `src/tracker.ts`: the REST client. Both pure, tested in `test/writes.test.ts`.
- `src/views.ts`: filters, the view in the address, and saved views. `src/group-by.ts`: the table of Group by keys.
- `src/home.ts`: what Home shows (flow segments, the top of the queue, what's next, the team's waits, the agents
  now, root blockers, red mains and the system strip, the aging points, the cumulative flow and the feature lights), pure and tested in `test/home.test.ts`. `src/ui/home-view.ts` draws it.
  `src/seen.ts`: the last-seen mark and the "Since you were last here" diff, tested in `test/seen.test.ts`.
- `src/feature-graph.ts`: the dependency graph's statuses, filters, fold of finished work, list form and address; `src/ui/graph-view.ts` draws it. Pure part tested in `test/feature-graph.test.ts`.
- `src/keys.ts`, `src/palette.ts`, `src/list.ts`: the shortcut registry, palette ranking and stage grouping.
  All pure, tested in `test/`.
- `src/ui/`: the views (shell, Home, filter bar, list, board, panel, palette, shortcuts, saved-view dialog, status line), `tokens.css` for colour, space and
  type, and `app.css`.
- `check/`: the headless Chrome check and its fixture log.
- `../wasm`: the Rust crate that wraps `core`'s fold for the page.
- `../wasm/golden`: logs and the state the native fold gives for each. The wasm fold must match them in
  `test/fold.test.ts`, and the native one in `wasm/tests/golden.rs`.
