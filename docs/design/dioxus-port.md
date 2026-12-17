# The Dioxus port

The dashboard was TypeScript drawn by hand over the fold in `wasm/`. `app/` is the same page in Rust with
[Dioxus 0.7](https://dioxuslabs.com/learn/0.7/), so one codebase draws it on the web, as a desktop app and on
phones, in the GetFelix design language (the specimen-dark look). It reads the log through the tracker's own fold
(`kbl-wasm`'s `Folder`, used as a Rust library), so every count and age matches the tracker.

The port landed in parts, and the last one (13e) removed the TypeScript page. `dashboard/` now holds only what
serves the app: the image, its nginx config and its Content-Security-Policy script.

| Desktop, 1440 wide | Phone, 390 wide |
| --- | --- |
| ![Home in the specimen-dark look](img/dioxus-home-dark.png) | ![Home on a phone](img/dioxus-home-phone-dark.png) |

## Running it

```sh
cargo install dioxus-cli@0.7.12 --locked     # dx
cd app
dx serve --platform web --features fixture   # Home over the built-in log, at a pinned time
dx serve --platform desktop                   # needs KBL_LINK, below
cargo test --no-default-features --features desktop
```

The web build reads the view link from its own address, as the TypeScript page did:
`?gateway=wss://<gateway>/ws&room=...&token=<ID token>` (see [deploy.md](../deploy.md)). The desktop build reads
the same link from `KBL_LINK`. The `fixture` feature draws `app/fixtures/home.json` when the link names no
session; `node app/fixtures/make-home.mjs > app/fixtures/home.json` writes it. To sign in from the desktop or a phone,
add the tracker to the same link: `&tracker=https://<tracker>` (https, or http on this machine). Desktop on Linux needs WebKitGTK
4.1, GTK 3, libsoup 3 and libxdo.

`dx` 0.7.12 warns that it is newer than the `dioxus` 0.7.10 crate; there is no 0.7.12 crate, and the two work
together.

## Layout of `app/`

- `model.rs`: the fold's rows, as serde structs.
- `board.rs`: the fold, and a snapshot of every row the page reads.
- `follow.rs`: the gateway protocol (join with `read`, read pages until one is empty, subscribe, resubscribe on a
  gap or `subscription_ended`, stop on a fatal code or a newer record format). No socket in it, so the tests
  drive it with plain messages.
- `net.rs`: the one platform seam. A WebSocket, a sleep, the clock and the opening link: the browser's own on
  the web, tokio and tungstenite on desktop and phones.
- `session.rs`: which gateway, room and token to use, with the TypeScript page's rules and storage key.
- `tracker.rs`: the tracker's `/v1` client: who is signed in, agent eligibility, and the session calls. Its
  outcomes and refusal reasons are `writes.ts`'s.
- `logic/`: ports of the page's pure modules (`home.ts`, `inbox.ts`, `views.ts`, the metrics and card helpers),
  with their tests.
- `app.rs`: the signals the page draws from and the task that feeds them.
- `ui/`: the shell and the views. `assets/tokens.css` is the design language's file as is; `assets/kbl.css` is
  KBL's components, built from the tokens and nothing else.

`app/` is its own Cargo workspace: the desktop renderer pulls in WebKitGTK and about 400 crates the rest of KBL
does not need, so `cargo test` at the root stays as it was. CI checks it in its own job, `dioxus app` (12a).

## Design calls

- **The specimen, not just the tokens.** The shell, nav, cards, hero gradients, chips, donut and gauge follow
  `specimen.html` class for class: the nav on the panel with magenta section labels and a violet bar on the
  current view, a 12-column grid of cards, at most two hero cards a page.
- **Home's two heroes** are the figures the page is about: the stage slowest to move (its oldest item past the
  stage's own p85), and the longest wait on a person. The stat cards are open work and default branches green.
- **Holding work back** (red default branches, root blockers) shows only when there is something to fix, with a
  red edge, ahead of the charts.
- **Oldest in each stage** is a bar per stage against that stage's p85, in the bar gradient, red once past; the
  tick is the p50. It carries the footer's sentence naming the slowest stage.
- **The donut** groups Proposed and Blocked as Other, as the specimen does; its counts are the flow strip's, so
  children nested under a root in the same stage are counted once.
- **Nav** shows only views that exist: Home, All work, Needs you, Blocked, Features. Metrics, Workers, Sources
  and Spend join it when their parts land (Sources under Settings in 8a), rather than as links to nothing.
- **No style attributes.** Sizes go in SVG attributes and colours in classes, so the page's `style-src` can stay
  `'self'`. Fonts load from `assets/fonts/fonts.css` beside the files.
- **Links keep working.** A TypeScript page's link opens the same view here (`?view=inbox` is Needs you; a list
  parameter opens All work), and the token is taken out of the address as soon as it is read.
- **What is moving** runs the source-to-worker chain from the log. Signed out, the Match step shows as unknown;
  signed in, it reads agent eligibility from the tracker, checked again every five minutes while Home shows.
  Its counts are links that open All work on the same filter as the TypeScript page.
- **System** flags stale, silent and lagging sources and workers from the log, and, signed in, published specs
  the tracker has not copied in time, as the TypeScript page does.
- **Sign-in on the web** is the tracker's own: with single sign-on, the provider buttons lead to
  `/v1/auth/login`, the session cookie renews the access token before it runs out, and a gateway session from
  sign-on renews its ID token once when the gateway refuses it. Pasting a person token sits behind Advanced, or
  is the whole form when the tracker has no sign-on. The page keeps the person token in this tab only, as the
  TypeScript page does.
- **Sign-in on the desktop** talks only to the tracker that `tracker=` in the link names. With single sign-on,
  a provider's button opens the system browser and the app waits at a listener on 127.0.0.1 for the tracker's
  one-time code, trades it with its PKCE verifier, and keeps the refresh token in the system's keychain, so a
  restart signs back in ([native-sign-in.md](native-sign-in.md)). Without a view link it follows the gateway the
  tracker names, as the web page does. A pasted person token is kept in memory only. Save as pull request opens
  the tracker's one-time start link in the same browser and follows the save in the log.
- **Sign-in on phones** works as on the desktop, with `kbl://signed-in` as the redirect the system browser hands
  back, and the refresh token in the phone's keychain (12k). A phone has no `KBL_LINK`, so a `kbl://open?…` link
  with the view link's query names the board; the app asks before it opens one and keeps it for the next start.
- **The account chip** sits with the connection chips at the top of each view: Signed in as, with Sign out, or
  Sign in where a tracker can be reached. Signed in as someone outside the link's team, the app says so rather
  than showing another team's work.
- **Aging work** draws each item as a dot in its stage's column, in tone colours (fine, past p50, past p85) with a
  shape for each tone, so the reading does not rest on colour. Dashed lines mark p50 and p85; the p50 label hides
  when the two lines are too close to read. At most 300 dots; the rest are counted in the note. On a phone the
  chart scrolls sideways rather than shrinking its dots.
- **Cumulative flow** stacks the last 14 days by stage, in the donut's colours, with Proposed and Blocked as Other.
  It waits for three days of history before drawing a shape.
- **Charts scale by `viewBox`** and fill their card, with no sizes in style attributes. Clicking a dot and the
  Metrics links wait for the item panel (part 5) and Metrics (part 7).
- **All work** is the specimen's list card, one card per group: 40 px rows on hairlines, the id in mono and
  muted, the title, then a muted line with why it waits (or the agent working it) and its properties. Chips at the
  row's end say the request's state, what it holds up, overlapping files and the triage child, each in words; the
  assignee is a small initials disc with the name for screen readers. The selected row is the nav's accent
  bar on accent-soft.
- **The board** is a card per stage column with its count and age figures (oldest, p50, p85) under the title,
  and the items as inset tiles. Grouped, it becomes swimlanes: a panel per group with the same columns, folded
  like a list group. One Tab stop per column; j, k, h and l move within and across.
- **The bar over the list** keeps the TypeScript page's controls in one row: search with its `/` key, List and
  Board as a segmented pair of chips, Child cards as a toggle chip, Group by, then a select per recorded facet
  with each value's count. On a phone the facets fold behind a Filters chip that counts what is set.
- **Rows and cards are buttons for now.** A click or a key selects; Enter and the item panel come in part 5, so
  nothing on the list pretends to open yet. A root's sub-task chip opens its children under it as plain rows.
- **Blocked** opens here too, as the same list scoped to what a link or prerequisite holds back, with what each
  waits on. Its marks and bulk bar come with part 6.
- **Keys and the palette** list only what the app does now: moving, search, layout, filter, group, fold, child
  cards, saving a view and the views. The palette also finds filter values, groupings, saved views, features
  and items; an item the list does not show opens plain All work with it selected. Part 13b adds the rest of
  the TypeScript page's keys; see "What 13b closes" below.
- **Saved views** use the TypeScript page's storage key on the web, so both pages see the same views. On the
  desktop they last for the run, until the packaging part gives the app a place to keep them.
- **The item panel** is a third column beside the page from 1280 px up (440 px, its own scroll, the nav's
  panel colour), a drawer over the page with a scrim below that, and the whole width on a phone. It reads only
  what the log recorded, in the TypeScript page's order: Now, the fields, Same files, the hand-off, Story,
  Linked work, Activity and Attempts. Each block is a small card on the panel; section names use the nav's
  magenta label style. The Stage facet is not repeated under the Stage field, which already says it.
- **Opening** is a press on a row, a board card or a child in a root's strip, or Enter on the selected row.
  The open item goes in the address as `item=`, so a link, Back and Forward open and close it. Escape closes it
  before it clears the search, and the focus goes back to the row. Moving with j and k selects without changing
  the open item, as on the TypeScript page. Ids in the panel are links that open that item; on the web a
  modified click opens a new tab.
- **Part 5 is split.** 5a is the panel as a reader; 5b adds its actions (claim, answer, block, redo, the summary
  mark) and the write dialogs, which need the tracker client from part 3.
- **Writes (5b)** port `writes.ts` whole except advice, which comes with triage in part 8. Each write is
  checked against the log as it is when it is sent, not when its dialog opened, and sent one at a time, so a
  bulk action never takes more of the team's in-flight slots than one person clicking. A redo writes its note
  first and sends the redo with the note's offset. A refusal that says the token is no longer valid signs the
  page out, as a refused token does at sign-in.
- **Actions** sit under Now in the panel, in the TypeScript order: take back a policy acceptance; block and
  lift; accept, reject, close, flag and unflag; take and assign; needs; the note to the agent; tier; the answer
  form. Reject and Close are outlined in the danger colour in the panel and filled only in their confirm, so the
  panel's one filled button stays the safe one. A busy write marks every button `aria-disabled` rather than
  `disabled`, which would drop the focus. The answer and note forms are components of their own, so a live
  record never wipes half-typed text.
- **Confirms** never put the focus on the send button: the tier, the reason or Cancel has it, so a stray Enter
  cannot send a write that has no undo. A confirm whose items all changed since it was asked says so and sends
  nothing.
- **The activity line** (what the last batch did, with Undo for tier changes and Dismiss) is ported now, at the
  top of Home, All work and Blocked. The bulk bar it shares a box with on the TypeScript page comes in part 6
  with marks. Until then the keys and palette commands for writes act on the open item, or else the selected
  row.
- **Redo from a key** (R) starts from the newest decision; a decision's own Redo from here button picks it. The
  TypeScript page also used the decision the keyboard was on, which part 6b adds.
- **A block's date** is the start of that day where the viewer is on the web. A native build has no time zone
  database, so it uses the start of the day in UTC.
- **The built-in log** (`fixture` builds only) takes `as=NAME` to show the page signed in, against an address
  that answers nothing, so every write ends "Not sent", and `dialog=` to open a write dialog on the open item.
  Screenshots of the write flow use these; a normal build ignores them.
- **Needs you (6)** is a list view of All work that never shows a board and never groups by anything but the
  wait, oldest first. Its kinds (questions, triage, review findings, decisions, waiting outside) are chips in
  the toolbar, each with its count for the viewer, in place of the TypeScript page's sub-list under the nav
  entry. The nav keeps one entry per view, so a phone's wrapped nav stays two lines, and the chips scroll
  sideways on a phone rather than wrap.
- **Each waiting row** carries what the person needs to act without opening the item: who owns the wait (or
  that anyone in the team may answer), how long it has waited and how many items it holds back. A wait with no
  owner is marked overdue after a day. It is only marked: nothing is chosen for it. Under that sit the
  question with the agent's recommendation and its options, or the proposal with Accept and Reject, or the
  handoff and the block, unflag and close actions. Retries, notes and assigning stay in the panel.
- **Digits** 1 to 9 press the matching option on the row that has the focus, the way the TypeScript page's
  keys did. They do nothing while a field has the focus or with a modifier held. Each option shows its digit,
  and carries `aria-keyshortcuts`.
- **Answered** lists the answers on their way to a worker under the list: who answered, what, and whether an
  agent has picked it up (taken from the first claim after the answer). It drops an item once a worker
  finishes it or asks again.
- **Marks** are a checkbox at the start of every row on All work, Blocked and Needs you, and a marked card on a
  board shows Selected. X marks the selected row, the palette can mark everything shown or clear the marks, and
  Escape clears the search and then the marks. Marks on items the log no longer has are dropped, and a write
  drops the marks on the items it reached.
- **The bulk bar** sits in the box above the title with the activity line, and only while something is
  marked: the count, set the tier, accept, close, flag and unflag, each showing how many items it reaches and
  shown only when signed in and at least one marked item allows it, then Clear selection. Close is outlined in
  the danger colour and goes through the same confirm as the panel. The keys and palette commands for writes
  act on the marked rows the list shows, else on the open item or the selected row.
- **Not in part 6:** editing triage advice waits for triage in part 8. The TypeScript inbox's project filter
  is not ported, since no other view scopes by project yet. Home's signed-in queue (answering from Home),
  "since you were last here" and the story focus for R are part 6b.
- **The built-in log** also takes `marks=ID,ID` and `kind=KIND`, for screenshots of the bulk bar and a kind.
- **Home's queue (6b)**, for a signed-in viewer, is their own Needs you, oldest first and five at most, each row
  with the same strip as Needs you, so a question can be answered and a proposal accepted from Home; digits work
  there too. With nothing waiting it says "You're clear." and names the item likely to need them next. Signed out,
  Home keeps the team's "Waiting on people" card.
- **Since you were last here (6b)** is ported from `seen.ts`: new questions, red checks, merges and done items on
  root items since the viewer's mark, each a link to the item, with Dismiss to move the mark on. It shows only to
  a signed-in viewer once the log has caught up, and never on a first visit. The marks are one map in local
  storage under `kbl.app.seen`, keyed by gateway host, room and person, rather than one key each, so pruning marks
  older than 90 days needs no way to list keys and works the same on every build. Desktop and phones keep it for
  the run until part 12 gives them a file; the TypeScript page's update from another tab's Dismiss waits for that
  too, and the next load reads it.
- **Redo from a key (6b):** R inside a decision of the story redoes the open item from that decision, as the
  TypeScript page did; anywhere else it starts from the newest decision of the marked or selected item. A
  decision takes the focus when clicked or reached through a reference.
- **The built-in log** also takes `since=N`: the viewer was last here when the log held its first N records.
- **Metrics, Spend, Prices and Workers are pages (7)** in a new Team section of the nav, not the TypeScript page's
  modals. The specimen is a dashboard of cards, so a modal over it hid the numbers it sat beside; as pages they
  take the same grid, chips and cards as Home, open from the palette and from a link (`view=metrics`), and keep
  the window the reader picked while they stay on the page.
- **Metrics (7a)** folds its report from the same log as every other view (`metrics_json` in kbl-wasm) for the
  last 7, 30 or 90 days, 30 by default: done items with a per-day bar chart and weekly counts, time in each
  stage, rework, cost per done item and by model, and how much a person stepped in. Trust in summaries is read
  from the tracker's `summary-trust` route, counts first so a small sample is never hidden behind a percentage;
  signed out, the card offers sign-in. No figure names a person or an agent, as in the TypeScript page.
- **Spend (7b)** is a page of cards: the total on a hero card with its lower-bound note, By model beside it with
  a "Check pricing" chip on a model priced more than 90 days ago, units waiting for a price (a signed-in person
  prices each in place), and per root, per repo and per reviewer tier with each row's share drawn as a bar. Per
  root shows the ten largest and a "Show all" button, since a busy log has hundreds of roots. A root opens its
  item in the panel. The TypeScript page's `price_age_days` link parameter is not read yet; it comes with
  settings in part 12.
- **Prices (7b)**, the TypeScript page's "Models and prices", has one card per model with each unit's price,
  since when, its source, usage and later prices, and the history folded under a disclosure. Set or Change opens
  the form in the card. A change to a price in effect shows old to new and needs the confirm box ticked, and the
  request carries the price it replaces, so the tracker refuses it if someone changed the price meanwhile; the
  form also checks again at Save against the newest fold, as the TypeScript page does.
- **Workers (7c)**, the TypeScript page's Workers dialog, is a page: live, holding and ended counts on three
  cards, the pools under Start agents, then one card per supervisor with a table of its workers (state, the
  heartbeat for a live one, what it was launched with, what it holds and since when) and a Stop for each live
  worker. Stop all, for a group or for every group, asks twice, as the dialog did. On a phone each worker's row
  stacks, with its Stop at the right. The pools are read on open, on sign-in or sign-out, and every 3 seconds
  while the page is open, so a request reads Requested, then Acknowledged, then its counts. Signed out, Start
  agents offers sign-in, which also lets a person stop a worker. The app has no project picker yet (part 8), so
  the page lists every supervisor and a request names no project, which the TypeScript page also does with no
  project chosen; the tracker then holds the request to the supervisor's own binding.
- **Sources (8a)**, the TypeScript page's "Settings: Sources" dialog, is a page in a new Settings section of the
  nav. Its three tabs (Sources, Connections, Templates) are chips, as the Metrics window is. The Sources tab has
  four cards (sources and how many are paused, arrivals in the last day, open items, failing repositories), then
  the table with search, a status filter and Pause, Resume and Remove for the marked rows. A bulk action asks a
  second time in a panel above the table that names each source with its open items, as the dialog's confirm
  did. A source's name opens its detail beside the table on a wide window and under it on a narrow one: its
  fields, Dry run, Pause or Resume, Remove, the dry run's report and the rules as its worker reads them. On a
  phone each row stacks, with its counts on one line. Connections lists each connection with a Remove that
  stays off while it has sources, and a form for a new one checked with the same name and secret rules the
  tracker uses. Templates lists each template with its rules. Status comes from the work log as the dialog's
  did: open items and arrivals per repository, and Failing for a repository the fold records as stalled.
- **The rules editor (8b)** is the dialog's: rules from a template with overrides, or rules of the source's own,
  shown as a form one rule at a time or as JSON, with core's check under it after each edit (`check_source_rules`
  for a source, `check_template_rules` for a template, the same kbl-wasm calls the dialog makes). Edit rules
  swaps the source's detail for the editor in the same column; Dry run tries the rules as they stand without
  saving them, and Save rules is off until core passes them. The form keeps a field as typed until the person
  moves to another rule, so `bug, ` reads back as typed while the rule holds `["bug"]`.
- **Add sources (8b)** is a panel above the table, like the bulk confirm, not a modal. Its Rules choice for a
  source's own rules saves one rule that proposes (every import waits for a person), so what it adds matches its
  label; the dialog saved a rule with an empty mode, which its own form would not accept. Newly typed sources start
  ticked; one already added says its rules are replaced. With "Resume after a dry run passes", each is resumed
  only once a worker's read-only listing of it passes. With no connection yet, Add sources opens Connections.
- **Templates (8b)** open beside the list: New template asks for a name first (the same key rule as a
  connection's); an existing template's name stays as it is.
- **The page's requests run in the page's own scope**, not the part that started them, so a bulk action or an
  add goes on after its panel closes.
- **Signed out, or with no team**, the page says why in one card and offers sign-in, as the dialog did.
- **A pool request's id** takes its random part from the browser's `Math.random` on the web and from a hasher the
  standard library seeds per process on desktop and phone, so no new dependency comes in for it.
- **The built-in log** now has an Opus price imported long ago, a Sonnet price set for next week and Haiku usage
  with no price, so both pages show every state. `edit=MODEL:UNIT&to=DOLLARS` opens a price form, for screenshots.
- **The built-in log's tracker** answers the trust read with a small sample, and the pools read with a running
  pool and a supervisor gone offline, so both pages can be seen whole. It also answers the Sources page with
  two connections, five sources (one paused), a template and a passing dry run; `tab=connections|templates`,
  `source=ID`, `edit=1`, `dry=1`, `confirm=pause|resume|remove`, `add=1` with `typed=` and
  `template=NAME|new` open those states, for screenshots. Four imported KBL issues and a person's triage answer
  on one of them show the waiting list and the advice editor; `project=KEY` scopes the page, `triage=1` opens
  Queue triage (`triage=result` shows a sample result, since the built-in log sends nothing) and `advise=ID`
  opens the advice editor on that item.
- **The project scope (8c)** is the shell's picker, the first thing under the brand: All projects, then each
  project with its open count, Unassigned last and only when it has open work. `?project=KEY` carries it, so a
  link or a reload keeps it, and each switch is a history entry. Decision: a switch clears the marks and closes
  the open item, because both were chosen from the other project's list. Under a project the title reads
  `GetFelix/KBL / Home`, and a key the log has no work for says so above the page with Show all projects.
  Waits on a person are tracked over every project, so a switch does not reset them.
- **Queue triage for existing issues (8c)** is the backfill dialog: on Home, the Admission row offers it when it
  fails, a project is chosen, and the page is signed in. It reads the waiting issues first and lists them,
  then queues triage for them and lists what was queued, skipped and why, and what failed. The request runs in
  the dialog's scope, as the TypeScript dialog's did, since it names the issues the preview showed.
- **Adjusting triage's advice (8c)** is on Needs you, key 3 on a proposal: what the item waits on and what it
  splits into, saved with the answer it was read against, so a newer triage answer refuses it. Decision: the
  dependency check reads every project's items, because a dependency can live in another project.
- **Features (9a)** is a list and a page, both under `?view=features`; `&feature=ID` opens one, so a link or a
  reload keeps it and Back returns to the list. The list sorts red first, then by title, each row with its light,
  why, owner and counts. The page puts the light and its reason at the top, then two columns: Conditions,
  Decisions, Proposals and Thread on the left, Work and Spec on the right, one column at 960px and under. Each
  condition names the record that holds the light (an open proposal, an open question, a ruling not in the spec,
  undone work) and jumps to it. Decision: a feature belongs to the project of its target's source and repo, the
  same key as its items, and one with no target is Unassigned; so the project picker now scopes the Features
  count and list too. The page reads what the viewer may do from the tracker once per feature and viewer, and
  each control says why it is off (signed out, still checking, or the tracker's reason). This part wires the
  writes that are a text box and a button: propose, comment or ask a question, reply, resolve, and retry a failed
  write-back. Decision: the controls that open a dialog are left out of 9a rather than shown disabled, and come
  with 9b and 9c. A 403 that
  carries the tracker's reason keeps the person signed in and shows the reason; any other 401 or 403 signs them
  out, as elsewhere. Home gains Feature lights above Looks stuck: the viewer's red features with each reason,
  and a count of their others. System's spec-freshness flag now links to the feature. The fixture carries three
  features (one red with an open proposal, an open question, a ruling not yet in the spec, one posted and one
  failed write-back; one gray; one closed); `feature=ID` opens one.
- **Feature dialogs (9b)** are the commit panel, publishing a spec commit, and the reason box. The panel commits
  a decision, supersedes one, accepts a proposal (its title fixed, its text editable, sent only when changed), or
  writes the decision for an accepted proposal whose number is reserved, which the Commit button names when one
  is. It sends the log version the page showed when it opened; when the tracker answers `rulings_moved`, the
  panel keeps what was typed, lists the current decisions above it, and sends against the new version on the
  next press. Decision: opening the panel reads the tracker's page again, keeping the last answer up meanwhile,
  so its built-on-an-older-set list is the tracker's list as it is now and the buttons do not flicker to
  "checking". Publish takes a commit id or a link, ticks the decisions no published commit covers, or the ones
  the spec's `kbl:` markers name when ingest read that very commit, and shows what publishing would do by the
  fold's own publish run (`Folder.publish_preview`): the split it opens, at what depth, and the budget before
  and after, or why it would be refused. Decision: the preview runs on each change rather than after a pause,
  because the fold answers in well under a frame. Reject, close and reopen take a reason of up to 1 KiB.
  Every dialog holds its button while the write is out, shows the tracker's refusal in place, and on success
  closes, says what it did in the page's status line and puts the focus back on the button that opened it.
  Publish is off until a spec file is linked, and says so. The built-in log opens one with
  `fdialog=commit|finish|publish|close|reopen|supersede:N|accept:N|reject:N`, and `fcommit=SHA` fills the
  publish box.
- **Feature forms (9c)** are New feature on the list, and Link spec, Change owner and Raise budget on a page.
  Each checks its fields against the tracker's limits before sending, puts the problem next to the field it is
  about (or the field the tracker's refusal names), and keeps what was typed. New feature shows for a person the
  tracker says may create one (`create` on `features/mine`), read when the list opens and again once a minute
  old; an error is asked again after a backoff that doubles to a minute. Anyone else sees who can create one.
  Its source list is the team's connected vendors with their repos suggested, or GitHub, the tracker's default,
  when none is connected or they cannot be read. Decision: the dialog opens at once and fills in the sources when
  the tracker answers, because the press should answer at once and the title comes first anyway. Each opening
  carries one `request_key`, so a create whose answer was lost is the same request when sent again; a create
  opens the new feature's page, which says it was created and takes the focus. Linking a spec is the deciders',
  raising the budget the owner's or an admin's, changing the owner an admin's; a closed feature takes none, and
  each button says why when it is off. The built-in log opens one with `fdialog=new|link|owner|budget`, and
  `create=0` shows the list to someone below triager.
- **Dependency graph (9d)** is a tab on a feature's page, beside Overview, with its own address (`tab=graph`,
  `gview=list`, `status=`, `blocked=1`, `critical=1`, `node=`). It reads the fold's `feature_graph_json` only
  while the tab shows, so the overview pays nothing for it, and draws the fold's own layout: nothing in the app
  recomputes columns, the critical path, chains or the start order. The drawing and the list form come from the
  same filtered nodes, so they cannot disagree. Tab visits each box left to right, arrow keys follow a link back
  or on and step within a column, Enter opens the item, and focusing a box selects it and highlights what must
  finish first; plus, minus and zero zoom. Past 80 boxes each run of finished work folds into one box, and
  Enter on it shows the run. Decision: a box cuts an id past 14 characters, because a split's generated ids run
  past the box and hid the status; the tooltip and the screen-reader label still name it whole. Decision: the
  Artifacts tab comes with the docs work in part 10, because a tab with nothing behind it is a dead end. A new tab or form makes a history entry, and a
  filter or a selection replaces the current one, as on the web page. Opening another feature starts on its
  overview. `app/fixtures/home-tail.jsonl` holds the records written by hand for the later pages, so
  `make-home.mjs` writes the whole fixture again.
- **Artifacts tab (10a)** is the third tab on a feature's page (`tab=artifacts`). It reads the tracker's
  `features/docs/get` when it opens and again after each write it sends, and again when the page's own fold
  shows a new proposal or a decided one, keeping the last answer up while the new one comes. It lists the linked
  files by kind with what ingest read of each, the proposed links with Accept and Reject (Reject asks for its
  reason in place, Escape cancels), how the artifacts relate, which items change or read which artifact, and the
  dependencies, with the four forms that link a file, relate two files, link an item to a file and add a
  dependency by hand. Every button stays on the page when it cannot act and says who can. Decision: the built-in
  log answers the tab from `app/fixtures/docs.json`, a page written by hand, because ingest reads never reach the
  log, so the fixture has no other way to show reads, failures and saves; the feature's owner may do everything
  there and anyone else may only look. Decision: the tab label carries no count, because the count is only known
  after the tracker answers and a label that changes on its own reads as a new tab. A doc row has Open (from 10c) and Unlink. The palette's "Show
  proposed links" opens the tab and puts the keyboard on the queue once it is drawn.
- **Flowcharts and code (10b)** fill the rest of the Artifacts tab. Flowcharts sit above the proposed links:
  each linked flowchart with what ingest read, and each step it binds with the items that change the file the
  step names, at the status the log records. The code section sits under the items: each repo with its call
  graph index and analysis, the items linked to symbols with Remove, a "Show call graph" toggle that reads the
  stored slice and draws it, the symbols two items both change, and a form that searches the index and links an
  item to a symbol. Decision: steps come from the page's own fold (`flows` on the feature), not from the tracker's
  docs answer, because the fold moves with every record and the docs answer is only read when the tab opens, so a
  step's status stays live. A bound step has Open, which opens the file it binds in the
  editor (10c). Decision: the built-in log gets real doc records
  (`app/fixtures/home-tail.jsonl`) for four artifacts on f-views and one ingest read of the flowchart, so the
  fold computes the steps the same way the server does; fv-3's read of the API file is left out because it made
  fv-2 wait on fv-1 and moved Home's first blocker. Decision: code reads (symbol search, slice) go through one
  `code_read` and the built-in log answers them from `docs.json`, so the screenshots show a drawn slice and
  search hits; the fixture link takes `slice=REPO` and `search=QUERY` to open both without a click. Decision:
  the slice is drawn with the feature graph's geometry, callee left of caller with an arrowhead, linked symbols
  in the accent, because it is the same kind of picture and the eye has already learned it; every call is also
  listed as text under "Every call drawn". Decision: the link form says "The feature names no repo yet." when
  no repo is indexed or failing, because the repo list is the feature's own repos and nothing else can fill it.
  The palette's "Show flowcharts" opens the tab and puts the keyboard on the section heading.
- **Artifact editor (10c)** opens from Open on a doc row or a bound step and takes the tab's place until Back.
  It is a plain monospace text box with Text and Preview (Preview for Markdown and flowcharts), Open a copy
  from your computer, a Tab indents box, the problems with the text (size, hidden characters by line, invalid
  JSON for an API or model in `.json`) as buttons that move the caret to their line, a label that says where the
  text stands (draft here, save pending, PR open, published at a commit), and Save as pull request with Discard
  draft. Keys work in the text box: Ctrl or ⌘ S saves, Ctrl or ⌘ Alt M switches modes, F8 goes to the next
  problem, Escape leaves the box; the palette offers the same commands while the editor is open. The Markdown
  preview draws elements with text in them, never markup: links go only to http, https and mailto and show their
  host, a repo path shows as code and is not followed, and an image shows its description, not the image. The
  flow preview reads the text with the page's own fold, so each bound step shows its items at their recorded
  status as the text changes, and lists the diagram, the binding problems and the source. Decision: the desktop
  and phone apps save through a start link they open in the system browser and follow the save in the log (12j,
  12k, [native-sign-in.md](native-sign-in.md)); a build with neither the web nor an app renderer keeps Save off
  with the reason on the button. Decision: drafts
  use the TypeScript page's storage key (origin, feature, person, artifact, base commit), so a draft started in
  one opens in the other, and a draft under an older base is offered with a compare link but never restored on
  its own. Decision: the draft is kept on every change, so leaving a kept draft asks nothing; a way out
  asks "Leave the editor?" only when it would lose text: any way out (another view, another feature, closing
  the editor) when the text is too large to keep, and sign-out, which removes kept drafts (13a). The web
  build has the browser warn before a reload or close in the first case. Discard asks first, in place. Decision: the built-in log opens two linked files from `docs.json`
  ("texts") as if opened from the computer, and the fixture link takes `doc=A` and `mode=preview` to open the
  editor without a click. Decision: the decisions margin beside a spec moved to 10d and the model and API forms
  to 11, so this part stays one reviewable piece.
- **Decisions margin and compare (10d)** sit beside a Markdown text in the editor and in the Overview's spec
  column. The margin lists each section with the decisions its `<!-- kbl: D3 D5 -->` marker names and their
  supersede chains (a replaced decision is struck through and says "(replaced)"), the current decisions the
  text names nowhere with a Cover button each, and, in the feature's own spec file, the open proposals at the
  section they name with the page's own Accept and Reject. Sections, markers, Cover's edit and the diff all
  come from the core's walk (`spec_outline`, `spec_cover`, `spec_diff`), so the margin's coverage is what
  ingest would record. Cover writes through the text box's own insert, so Undo takes it out and the draft
  keeps it. Compare published commits reads the tracker's stored copy of two commits with the viewer's own
  token and shows the line diff by hunk, with the decisions each hunk's markers bring in or drop and what the
  two publishes said they cover. Decision: the section picker starts on the first section and keeps the
  person's pick; it does not follow the caret as the TypeScript one does, because reading the caret needs a
  round trip to the page on every move and the pick is one change away. Decision: a line that is only an HTML
  comment, such as a marker, does not show in the Markdown preview, because a rendered file hides it and the
  margin says so. Decision: a hunk names its section by the newer text's heading title, not its slug.
  Decision: the built-in log holds two published commits with stored copies (`docs.json` "copies"), and the
  fixture link takes `compare=1` to compare them without a click.
- **Model form (11a)** gives a model file a Form mode between Text and Preview, as the TypeScript editor
  does. Each schema of the file (the whole file, then each definition) gets a description box, a fieldset per
  field with its name, type, required box, description, format for a string, allowed values, what it refers
  to and the type of each item for a list, then Remove, New field and New definition. Every change is the
  core's own replacement (`model_edit`), typed into the text box with the browser's insert, so the draft keeps
  it and the form's Undo and Redo are the text box's own history. The form is drawn again from the new text
  each time, so it never holds a copy of the schema; a field or schema the core leaves to Text mode says why.
  The preview shows each schema's fields as a table and the references between schemas with the dependency
  graph's layout, with the same facts as a list. The model's problems join the text box's, once, and keep the
  file the core says to link, for 11b's button. Decision: the keyboard goes back to the control that made a
  change by an id hashed from the schema's pointer, the field's name and the control, so a rename or a new
  field lands on its own control even though the form is redrawn; when that control never appears the first
  control of the form takes it. Decision: in Form mode the text box stays in the page, out of sight and out of
  the tab order, because the form's changes are typed into it and a hidden box cannot take focus or keep
  history. Decision: the API form, its preview and the problems' link button come in 11b, so this part only
  shows the problem's words.
- **API form (11b)** gives an API file the same Form mode. Each path gets its own box with its name, the
  parameters every operation there shares, each operation's summary, operation id and description, its
  parameters, its request body and its responses, each body's media types and the schema each carries: a
  type written here, a schema of the file or a linked model. New path, New operation, New parameter, a request
  body, a response and a media type each have an adder, and Remove sits on each part. Servers, security and
  webhooks are shown and kept as written. Every change is the core's `api_edit`, typed into the text box as
  in 11a, so the two forms share their history, text boxes, menus and focus rule (`ui/model_form.rs`). The
  preview lists the endpoints with the models each accepts and returns, opening a linked one in the editor,
  then the relations the fold will derive once the text merges, and the files the text names that are not
  linked. Link it sits beside each of those and beside an unlinked-file problem in the problems list, for
  models too: it links the file to the feature in the same repo with its last segment as the title, as the
  artifact list does, and the docs are read again so the problem goes. Decision: Link it stays in the page
  when the person may not link and says why beside it, because a missing button gives no reason. Decision:
  a schema that already has fields of its own offers only a type, not a swap to a model, because the core
  refuses to drop the fields and a choice that is always refused is noise.
- **CI (12a)**: the `dioxus app` job installs WebKitGTK, then runs `cargo fmt --check`, the tests with the
  desktop renderer, and clippy with warnings as errors for desktop (all targets), mobile, the web build and
  the web build with fixtures, all with `--locked` against `app/Cargo.lock`. Decision: CI checks with cargo
  and not with `dx build`, because `dx` fetches its own tools at build time and the four clippy runs already
  compile every feature the bundles use; the bundles get their own job with the release. Decision: the job
  runs on every pull request, not only ones that touch `app/`, because `app/` builds `wasm/` and `core/` and a
  change there can break it.
- **Phone CI (12k)**: `app android` runs clippy for `aarch64-linux-android` with the runner's NDK compiler and then
  `dx build --platform android`, and `app ios` runs clippy for `aarch64-apple-ios` on macOS. Decision: the Android
  job builds the package with dx after all, because the app's own manifest and activity are only checked by the
  Gradle build; dx is pinned to the version the app uses and installed with `--locked`. Decision: iOS stops at
  clippy, because a bundle needs signing and the iOS code in the app is the keychain store and the link handler,
  which clippy compiles.
- **Light theme (12b)**: the theme comes as `main.ts` picks it: `theme=light` or `theme=dark` in the link wins,
  then the system's setting, and the palette's "Switch light and dark theme" flips it for the run. The root
  element carries `data-theme`, and the tokens carry both themes, so no component changed. Decision: the
  switch is not kept across runs, as on the web page, because the system's setting is the lasting choice and a
  kept switch would quietly override it. Decision: no button in the top bar, because the web page has none and
  the specimen is dark; the palette and the link are enough for the few who want light.
- **Orange theme**: a second accent beside specimen-dark's violet. `accent=orange` or `accent=violet` in the link
  wins, then the viewer's last choice, and the palette's "Switch violet and orange accent" flips it. The root
  element carries `data-accent`, and the orange block in `tokens.css` swaps the accent, its ink, its soft fill,
  the focus ring, the section labels and the two gradients, in both the dark and the light theme. The logo's
  bite (`--brand-mark`) takes the accent, so it is violet in specimen-dark and KBL's amber `#c86a1e` in the
  orange theme. Decision: the accent is kept across runs under `kbl.dashboard.accent`, like the density,
  because unlike light and dark no system setting stands for it. Decision: the block sits in the tokens'
  product block, so the shared palette NineLives copies is unchanged. The browser check runs every page in
  both themes with each accent, axe included.
- **Web build under the dashboard's policy (12c)**: Dioxus's `document::eval` and `document::Title` build a
  `Function` from a string, which the dashboard's `script-src 'self' 'wasm-unsafe-eval'` refuses; under that
  policy the 12b web build stopped before the first page drew. Every page step now lives in `app/src/dom.js`
  and `app/src/dom.rs` gives the views typed calls to it: on the web through wasm-bindgen, which ships the file
  as a module beside the wasm, and on desktop and phone by running the same file in the webview, where no page
  policy applies. Decision: one script file for all three renderers, because two copies of the steps would
  drift and the native webview takes the same JavaScript. Decision: no change to the policy, because adding
  `unsafe-eval` for the new app would weaken it for the old page too. Decision: arguments never go into script
  text (on the web they are wasm-bindgen arguments, in the webview they go through the eval's channel as
  data), so an id or a pasted value cannot change what runs. A test reads `src/ui` and
  fails on either call, so the next view cannot bring one back. Checked by serving the web build with the
  policy from `kbl-csp.sh` in WebKitGTK: the 12b build fails at start, this one draws, types a form change,
  undoes it, follows the system theme and sets the title with no refusal.
- **Served at /app/ (12d)**: the dashboard image builds the app with `dx build --release --platform web
  --base-path app` in its own stage and nginx serves it at `/app/`, beside the TypeScript page, under the same
  Content-Security-Policy and the same `/v1` proxy, so the port can be used against a real tracker before it
  replaces anything. The app keeps its views in the query string and asks the tracker at its own origin, so
  nothing in it changed for the path. Decision: one image, not a second one, because the app needs the same
  origin, policy and proxy as the page and a second image would duplicate the nginx setup. Decision: `dx` runs
  with `NO_DOWNLOADS`, so it fetches nothing at build time: `dx` and wasm-bindgen-cli come from crates.io at
  locked versions, wasm-opt from binaryen 129 checked against its published sha256, and esbuild from the
  dashboard's package-lock; its usage report is turned off. Decision: `KBL_APP=0` skips the stage and `dev/compose.yml` sets it unless
  `KBL_APP=1` is given, because installing `dx` and building the release wasm adds about ten minutes to the
  quick start's cold build; the release images build it, and the release job checks `/app/index.html` is there.
  Checked by serving the release build under `/app/` with the policy from `kbl-csp.sh`: Home draws with its
  fonts and styles and nothing is refused.
- **Browser checks (12f)**: a CI job, `dioxus app in Chrome`, builds the web app with the fixture at `/app/`,
  serves it with the policy from `kbl-csp.sh` and opens every view in headless Chrome in both themes, with
  the spec as text and preview, the API and model docs in their forms and the flow in its preview
  (`app/check/browser.mjs`). Each page fails the job on a policy refusal, a page error, an id used twice or a
  serious or critical axe-core finding, and its screenshot goes in the `app-screenshots` artifact; smaller
  axe findings are printed. Decision: this revises 12a's cargo-only CI, because `dx` now runs with
  `NO_DOWNLOADS` and every tool it calls is pinned (`dx` and wasm-bindgen-cli at locked versions, esbuild
  from the dashboard's package-lock), so the reason for keeping `dx` out of CI is gone. Decision: a job of its
  own, not steps in `dioxus app`, because the bundle and Chrome add several minutes and the two can run side by
  side. Decision: a debug build, because wasm-opt only shrinks the file and the check is about the page, not
  its size. Decision: the same bar as the dashboard's check (serious and critical fail, the rest is printed),
  so the two pages are held to one rule. Decision: the app ships its own `app/index.html`, the release
  template, because `dx`'s debug template adds an inline script and an inline style the policy refuses, so a
  debug build now serves the same page as a release. The page's `main` element no longer has `id="main"`,
  which every renderer's mount point already uses.
  The first run found two things, both fixed in 12f. Text in the docs' forms and preview margins was set in
  `--accent`, the fill colour, which reads at 2.6:1 on the dark raised surface; it now uses `--accent-ink`, the
  token for the brand colour as text (6.8:1 or better on every dark surface, 7:1 on light). And the fixture
  build asked `/v1/auth/providers` on every load, a 404 with no tracker behind it; with no view link the
  fixture skips sign-on.

## Parts

1. Shell, tokens, log follow (gateway and built-in log), fold, Home: flow, holding back, waits, agents, stuck.
2. The rest of Home: what is moving, System, the aging and cumulative flow charts.
3. Sign-in and the tracker client; on Home, agent eligibility and spec freshness.
4. All work: list, filters, search, grouping, board, saved views, keys, palette.
5. The item panel (5a, read only) and its actions and write dialogs (5b).
6. Needs you, marks and the bulk bar (6); on Home, the signed-in queue (answer from Home), since you were last
   here and the story focus (6b).
7. Metrics (7a), Spend and Prices (7b), Workers and pools (7c), as pages in a Team section.
8. Sources, backfill and the triage queue.
9. Features: list, page and Home's feature lights (9a), the decision and publish dialogs (9b), the feature
   forms (9c), the graph (9d).
10. Docs and the spec editor.
11. The model and API forms, the code view.
12. Desktop and phone packages, CI jobs (12a), browser checks (12f), light theme (12b), CSP (12c),
    serving it at `/app/` (12d), sign-on and saves in the desktop and phone apps ([native-sign-in.md](native-sign-in.md):
    the tracker's sign-on routes (12g), the desktop app's sign-on (12h), the tracker's saves from an app (12i), the app's
    save (12j), the phone app's sign-on and saves with Android and iOS CI jobs (12k)).
13. Retiring the TypeScript page: what the app still lacked (13a session safety, the editor's leave guard,
    `?price_age_days=`, carrying "since you were last here" over; 13b the keyboard and palette; 13c what the
    header shows across views), then serving the app at `/` (13d) and removing the TypeScript page (13e).

### What 13a closes

A read of both pages side by side found the gaps below; each now works as the TypeScript page does.

- A new view link is a new session: the person token kept in the tab under the last link is dropped, so one
  person's sign-in does not carry over to another's link.
- A stop a reload cannot fix (a refused room, a log newer than the page) forgets the tab's saved gateway
  session, so the next start asks for a new link instead of retrying a dead token. Signed in with single
  sign-on, the session is the sign-on's to end and stays. The stop says what happened in plain words for the
  codes that say (`signed_out`, `forbidden`, `newer_format`), keeps the gateway's own words below, and on the
  web offers Reload with what fixes it.
- Spend reads `?price_age_days=` from the link, as the TypeScript page did.
- "Since you were last here" reads the mark the TypeScript page kept for the same gateway, room and person
  (`kbl.dashboard.seen:…`) when the app has none, moves it to the app's own store and removes the old key, so
  switching pages does not start everyone over at a first visit.
- The editor asks before a way out loses text, as described under part 10 above.

### What 13b closes

Every command the TypeScript page answered now works in the app, from its key and from the palette.

- **G then F** opens Features, within a second, as in Linear's two-key jumps. The second key may land in the
  Group by field the first one focused. Decision: outside a list G only starts the sequence, because there is
  no Group by field there and jumping to All work on the way to Features flashed the wrong view; the
  palette's Group by still opens All work. The `?` list and the palette show it as "G then F".
- **On Features**, J, K, Home and End walk the feature rows, or a feature's thread, or its graph nodes and
  rows on the Graph tab. Decision: Home and End go to the first and last, where the TypeScript page moved
  one step, because that is what the keys mean everywhere else.
- **On a feature's page**, C goes to the comment box and D opens the commit panel (or Finish when a proposal
  is reserved); the palette adds Publish spec commit and Propose a decision. A command the tracker would
  refuse says why on the page instead, as its button does. Escape goes back to the list, onto the row it
  left. Decision: not from a field, because Escape in the comment box would drop a half-written comment.
- **Density** switches comfortable and compact, kept in this browser under the TypeScript page's key
  (`kbl.dashboard.density`), so both pages agree. Compact tightens rows, lines and cards and never goes under
  the 24 px target.
- **Theme** switches light and dark from the palette.
- **Go to feature** opens the palette with that typed in, and the palette lists each feature by light, most
  urgent first.
- **Link artifact** in the editor leaves it, through the same question as Leave, for the form that links one.
- **The palette leaves out what cannot run**: flag and unflag on a log that takes no flags, assign and needs
  unless signed in on a log that takes them, redo unless signed in, Go to feature with no features, and the
  feature page's commands off a feature page.
- **Dialogs keep their keys.** With a dialog over the page (a write, a feature dialog, sign-in, the leave
  question), page keys do nothing, as on the TypeScript page. Before, J could move the list under an open
  dialog, and Escape in the sign-in dialog also closed the item panel.

### What 13c closes

What the TypeScript page showed around every view now shows in the app too.

- **The tab's title** carries the viewer's Needs you count, "(3) KBL", so the queue shows without opening
  the tab. Signed out, or with nothing waiting, it is "KBL".
- **Above every view**: the red main line (repository, failing check, how many merged since), the
  review-full line while agents are paused ("review full: agents paused, 4/4: 3 in review, 1 in
  progress"), and the sources chip, which opens to each source's state and Manage sources. Decision: the
  review-full line only shows signed in, because the limit comes from the signed-in person's record for
  the team; signed out the app does not know it.
- **The flow line** sits at the foot of every view but Home, which has its own, and says so when the
  binding stage is paused for review.
- **Feature lights announce their changes**: when one of the viewer's features changes light, a status
  line read by screen readers says "Retention is now red". Decision: the first reading only records what
  was seen, so loading the page announces nothing.
- **Needs you under a project** says how many more wait on the viewer in other projects, with Show all
  projects.

### What 13d changes

The app is the page. The dashboard image serves the Dioxus web build at `/` and the TypeScript page at `/classic/`
for one release, so a team that finds something missing can still open the old page while it is reported.

- **Built at the root.** `dx build` runs without `--base-path`, and the TypeScript page builds with Vite's
  `--base=/classic/`, so each asks for its own files under its own path. nginx answers every path under
  `/classic/` with its one page, as it did under `/app/`.
- **Old links still work.** `/app/` and `/app` send the browser to `/` with the same query, so a saved view link
  opens the same view. Sign-in comes back to the path it started from (`safe_return` keeps any path on the
  origin), so signing in from `/classic/` returns there.
- **The quick start keeps the TypeScript page.** Decision: `KBL_APP=0`, which `dev/compose.yml` sets, still
  leaves the app out and puts the TypeScript page at `/`, because dx and a release wasm build would add several
  minutes to a cold quick start that already uses most of its 15-minute budget. Removing the TypeScript page
  (13e) takes its wasm-bindgen build out of the image and brings the app into the quick start.
- **Checks.** The browser check serves the fixture build at the site's root, as the image does. The release job
  checks that `/` is the app's page and that `/classic/index.html` is there.

### What 13e changes

The TypeScript page is gone. `dashboard/src`, its tests, its browser and budget checks, Vite, `tsc` and the
wasm-bindgen build that fed it are removed, and the image builds only the app.

- **The image.** `dashboard/Dockerfile` builds the app with `dx` and serves it at `/`. Its tools are installed
  before the source is copied, so a change to the source rebuilds only the app. `dashboard/package.json` keeps two
  packages: esbuild, which `dx` runs to bundle the app's script under `NO_DOWNLOADS`, and axe-core for the browser
  check. `/classic/` and `/app/` send the browser to `/` with the same query.
- **The quick start builds the app.** `dev/compose.yml` no longer leaves it out. The quick start's check reads
  the page's script and wasm the way it did; `dx`'s script also names wasm-bindgen's default wasm file, which it
  never loads, so the check requires one named wasm file per script to load rather than all of them.
- **dx comes from the Dioxus release.** Building `dx` from crates.io took about ten minutes of the image build,
  and with the app in every quick start that put the quick start at 928 s, over its 900 s budget. The image now
  takes `dx` from the Dioxus release tarball for its platform. Decision: pin each tarball by its sha256, as
  binaryen is, because the release publishes no checksums of its own, so the pins are the hashes of the
  tarballs as first downloaded and a changed file fails the build. The binaries need glibc 2.35, and the build
  stage (Debian bookworm) has 2.36. CI's own jobs still build `dx` from crates.io, where its time is cached.
- **CI.** The `dashboard` job is gone; the `app` and `app-browser` jobs are the page's checks, and `ci-ok` waits
  on them. The release job checks that `/` is the app's page.
- **Tests moved, not dropped.** The budget on a 10,000-item log is `wasm/tests/budget.rs`, run with
  `cargo test --workspace` (the fold's per-record growth, the flow read, and the layout of 200 items and 1000
  links). The contrast check on the design tokens is `app/src/contrast.rs`. `app/src/dom.rs#no_view_parses_html`
  fails the build if a view reaches for an HTML parser, which is what the TypeScript page's `dom.ts` promised.
  The fold and light goldens were already Rust tests in `wasm/tests`.
- **The threat model** cites the app's code for every dashboard row.
- **Not carried over.** The TypeScript page's browser check walked the page with Tab, checked landmarks and live
  regions, and timed the page's first paint and going live on a large log. The app's browser check runs axe on
  every view in both themes but does none of those yet.
- **Comments.** The app's modules still say which TypeScript file each came from. Those files are in the history
  before this part.
