# Dashboard UX

The dashboard is the page a person keeps open to see where the work is. It is the Dioxus app in `app/`, served by the image built from `dashboard/` ([dioxus-port.md](dioxus-port.md)); the TypeScript page this file first described was removed once the app replaced it. Its bar is set in
[work-tracker.md](../work-tracker.md#the-dashboard) and the style frame `prototype/intake-frame.html`: it should
feel like Linear, Jira or GitHub Projects, so nobody has to learn a new model. This page records what was wrong
with the first page, the conventions the dashboard follows now, the checklists it is held to, and the plan for
the rest (issue [#132](https://github.com/GetFelix/KBL/issues/132)).

| Before | After |
| --- | --- |
| ![The first page: one flat list](img/before-list.png) | ![Items grouped by stage](img/list-dark.png) |
| ![The first page with no token](img/before-setup.png) | ![Setup state with the next step](img/setup-dark.png) |

Phase 2: [board](img/board-dark-comfortable.png), [board, compact, light](img/board-light-compact.png),
[filters](img/filters-dark.png), [saved view](img/saved-view-dark.png), [save dialog](img/save-view-dark.png),
[board with the panel](img/board-panel-dark.png), [phone menu](img/phone-menu-dark.png),
[Blocked](img/blocked-dark.png), [Blocked on the board, filtered](img/blocked-board-dark.png), [Waits on in the panel](img/blocked-panel-dark.png).

Phase 3: [Needs you](img/inbox-dark.png), [sign in](img/sign-in-dark.png), [answer](img/answer-dark.png),
[write pending](img/pending-dark.png), [refused](img/refused-dark.png), [undo](img/undo-dark.png),
[bulk bar](img/bulk-dark.png), [confirm](img/confirm-dark.png), [signed out by the tracker](img/signed-out-dark.png).

More shots: [palette](img/palette-dark.png), [shortcuts](img/shortcuts-light.png), [panel](img/panel-dark.png),
[overlap](img/overlap-dark.png), [loading](img/loading-dark.png), [no match](img/empty-search-dark.png), [stopped](img/error-dark.png), [cannot reach the gateway](img/unreachable-dark.png),
[phone](img/phone-dark.png), [light list](img/list-light.png). These shots are of the TypeScript page;
`node app/check/browser.mjs <built dir> <dir>` saves a shot of every view of the app in both themes.

## What was wrong, worst first

1. **No structure.** One flat list in id order, no stage groups or counts, nothing to select, no detail.
2. **No keyboard model.** No `Cmd+K`, `?`, `/` or `J`/`K`; nothing on the page said what it could do.
3. **States were one grey line.** Setup, loading, empty and a fatal error looked the same and gave no next step.
4. **No tokens or brand.** System font, hard-coded colours, no KBL mark or amber, no theme control, no focus
   styles.
5. **Accessibility gaps.** No landmarks or skip link, the status line was not announced, and stage was shown
   by small caps text only.

Worse than all of these, the built page never got past "Reading history". Rollup decided the transport's
`onMessage` was the empty default it was declared with and dropped the call, so no record reached the fold.
`npm run dev` was fine, which is why nobody saw it. From then on CI ran the built page itself in Chrome, and it
still does for the app: `app/check/browser.mjs` opens the release-shaped web build on every pull request.

## Conventions

- **Keys.** `src/keys.ts` is the one shortcut map. The key handler, the palette and the `?` overlay all read it,
  so a key cannot appear in one and act differently in another. Keys copy Linear and GitHub: `Mod+K` palette,
  `?` shortcuts, `/` search, `J`/`K` and arrows to move, `Home`/`End`, `Enter` to open, `Esc` to close or
  clear. Single letters are ignored while typing. Commands with no key (theme) live in the palette.
- **Palette.** Every command and every item, ranked by a match at a word start (the earliest first), then
  anywhere in a word, then the query's letters in order (`src/palette.ts`). Each command shows its key, so the palette teaches the shortcuts.
- **List.** Items grouped by stage in board order (Needs you first, Done last) with counts. The stage comes from
  `core`'s fold; the page only orders and labels it. The focused row is the selected row; `Enter` opens it in
  the side panel and in the address (`?item=`), so a link opens the same view. Opening moves focus into the
  panel and `Esc` puts it back on the row. Rows are kept per item and only redrawn when the list changes, so a
  live record never takes the focus off the row you are on.
- **Cards and nesting.** A card leads with the upstream reference (`felix#1694`); the KBL id is in the panel
  header, and the panel links the upstream issue when the source is GitHub and the id names its repository
  (a card is itself a link, so it cannot hold one). Child work (triage, augment, review, splits) is nested under
  its root: the root carries a sub-task chip (`3 sub-tasks, 1 done`) that opens the children as links, and `C`
  or the Child cards button shows them as cards instead. A child that needs a person always stays a card. The
  Working column is the fold's Held stage: its cards name the agent, the attempt and when it last wrote
  (`active_ms`, the time of the holder's last record). A card says what holds it back: the item it waits on, the
  failed check, or the person decision. Properties are tier, source and the pull request with its checks.
- **Home.** The landing view, built for "what should I do now" rather than a list to scan: route, don't broadcast.
  A flow strip shows each stage's count and how old its oldest item is against the stage's p50 and p85; the
  stage the footer names as slowest to move gets a soft glow (still under reduced motion), and a stage opens All
  work filtered to it. Signed in, the viewer's queue comes first: the five oldest Needs you items with the same
  one-click actions as the inbox, then "N more". An empty queue says "You're clear" and names the review or merge
  most likely to want them next. Signed out, the queue's place shows the team's time waiting on a person (p50,
  p85, never a mean), the review load and Sign in. "Agents now" lists each worker and what it holds, with its last
  sign of life and Steer and Stop; there is no busy percentage and nothing is ranked. A red main and the root
  blockers that hold up the most work sit above the strip, because they hold everything else back. An approval
  never counts as review on Home; "Approved, not merged" is only a PR state. A count that changes on a live
  update bumps once; nothing loops but the live dot and the slowest-stage glow, and both stop under
  `prefers-reduced-motion`. "Recent activity", at the foot of Home, lists the last 20 claims, handoffs, questions,
  rulings and merges, newest first, each with its time, actor and a link. It holds still while pointed at or
  focused, and reads new lines out politely only while it moves. In one project's scope it shows those of the
  last 20 that are in the project.
- **Views.** The sidebar lists Home, All work, Needs you and Blocked, and the palette has a command for each. The view is in the
  address (`?view=blocked`). A bare address opens Home; an older link with a search, filter, grouping, layout or
  item but no `view=` opens All work, as it did. A sidebar link opens its view plain (no filters or search, as a list); the palette's
  Show commands change only the view, so Blocked composes with filters, search, the board and saved views. The
  sidebar counts every item in each view. Blocked lists only the items a link or prerequisite holds back; on those
  rows and board cards, in either view, the list says what each waits on, with the blocker's repo (or its source
  when it has no repo) only when that differs from the row's, and `release` when the blocker is merged and the
  link waits for its release. The panel lists the same blockers with their titles, each a link that opens it.
- **Board.** Columns are the list's stage groups in the same order, so switching with `V` never reorders
  anything, and the selection and focus stay on the same item. Keyboard pattern: one `Tab` stop per column
  (roving `tabindex` on the selected card, else the column's first), `J`/`K` and up/down inside a column, `H`/`L`
  and left/right across, keeping the row or landing on a shorter column's last card. We picked this over an ARIA
  grid because cards are plain links in a headed list, which every screen reader reads without a mode switch,
  and `Tab` still walks the board column by column. Movement is `moveBoard` in `src/list.ts`.
- **Filters.** Source, tier and repo come from what the log recorded: `tier` from triage or acceptance, `repo`
  from an `owner/repo#n` upstream id (or a target), `source` from the target or the import. A child item shows
  its root's. Values with no items are never offered, and a facet nobody recorded is hidden. Each filter is a
  native `<select>`, which owns its own keys; `Esc` and `Mod` chords still work there. The bar says
  "Showing N of M" with the active filters in words, and no match inside filters offers Clear filters.
- **Group by.** The list groups by stage, tier, repo, kind or assignee, or not at all, from the Group by select
  above the work, `G`, or the palette (`Group by: Tier`). Each group is a heading with a button that folds it, its name
  and its count, so `Tab` reaches it and `Enter` or `Space` folds it (`aria-expanded`). `J` and `K` walk only the rows
  on the page: a folded group is skipped, and folding the group the selection is in moves it to the nearest row left,
  as does a live update that lands the selected item in a folded group. Folds are kept per view and per grouping, in
  the page only. Groups come from a table of keys (`src/group-by.ts`), so a new field is one entry. Stage is the
  default; the Needs you view stays one list, oldest first, until a grouping is picked. On the board the columns stay
  stages and a grouping other than stage makes swimlanes: one row per group, each with the same columns, so a card's
  column still says its stage. A lane header is the same folding button (name, count, `aria-expanded`). Lanes are
  stacked, so `J` and `K` walk a column down through every open lane, and `H` and `L` move along the lane to the next
  column that has a card there. A folded lane has no cards to land on; folding the lane the selection is in, or a live
  update that regroups the selected card into a folded lane, moves it to the nearest card that is drawn. `Home` and `End`
  go to the first and last card of the column across the open lanes, and each column is still one `Tab` stop. Moving a
  card between stages is unchanged: its stage is the column, whatever lane it sits in. The grouping is shared with the
  list and lives in the address and saved views.
- **Saved views.** View, layout, search, filters and grouping are the address (`view`, `layout`, `q`, `source`, `tier`,
  `repo`, `group`), so a view is a link. The board was once `?view=board`; such a link or saved view still opens the board,
  and the page rewrites it to `?layout=board` when it reads it. Save view stores it by name in local storage, per viewer, and puts it in the sidebar, where the
  current one is `aria-current` and names the page. Edit renames or deletes; a name already in use is refused
  next to the field rather than overwriting a view. Storage is read in `try`/`catch`: blocked or broken storage
  leaves an empty sidebar, never a broken page.
- **Density.** Comfortable or compact, from the palette, remembered per viewer. Only tokens change
  (`--row-height`, card padding and gap, column width); compact rows stay above the 24 px target size.
- **Panel sections.** Above the fields sit Now (a sentence re-read from the clock every 5 s, no live region, so a
  screen reader is not interrupted by a ticking time) and the actions; below them Linked work, Activity and
  Attempts, with Handoff among the fields (the latest finished attempt's summary, recorded diff, checks, failed steps
  and the summary mark; also above the Needs you strip). Activity lists the newest record first, shows 30 and offers the rest, and folds a step's output
  tail; a fold a person opened and the focus stay put when a record redraws the panel. The data is
  `activity_json` in the wasm fold, read for the open item and its children only. Each event carries `refused`
  (the fold's reason) when the same accept or refuse verdict that left the state alone refused it; the panel lists
  such a record as refused and reads nothing else from it. Times are focusable and show their absolute value on focus. Screenshots in CI:
  `panel-now`, `panel-timeline`, `panel-history`.
- **Panel.** One labelled field per entry in `FIELDS` in `src/ui/item-panel.ts` (stage, the recorded facets,
  Waits on, Same files); a new detail is one module under `src/ui/`. "Same files" lists the open items that declare the same paths, with the suggested link, and their
  rows and board cards carry a text flag ("2 file overlaps") rather than colour alone. The notes come from `core` (`src/overlap.ts` only shapes them).
- **States.** Each has a heading, one sentence and the next step: setup (how to connect), loading (placeholder
  rows, `aria-busy`), cannot reach the gateway (nothing read yet, when the next try is), empty, no match
  (Clear search), nothing blocked, no such item, and stopped (the reason; a new sign-in link for a rejected or expired token,
  Reload for a log newer than the page).
- **Writes.** Every write is a tracker person route, sent with the viewer's own person token
  (`src/tracker.ts`), so the page can never do more than that person could with `curl`. The token is
  typed into Sign in, checked with `GET /v1/me`, and kept in memory for the tab only. The sidebar names the
  person signed in, and Sign out there drops the token. The page calls only
  its own origin's `/v1/...`, so no link can point the token somewhere else, and the tracker needs no
  CORS; serve the page behind the same host as the tracker (`npm run dev` proxies `/v1`). The panel
  offers only what the fold would take for that item (`CAN` in `src/writes.ts`): Accept in
  Triage and Proposed, Reject in Proposed only, a tier and Close on open work, and an answer form on an open question. Claim is not
  offered: claiming is an agent's, and the fold refuses `claimed` from a person.
- **Write states.** A write is pending, written, refused or failed (no answer, or not sent). While pending, the item's
  buttons are `aria-disabled` (not `disabled`, which would drop the focus) and say what is in flight. The
  activity line above the work is a status region that says what the last write did and, for a refusal, the
  tracker's own reason and code. It stays until the next write or Dismiss, never on a timer. The record
  then arrives live like any other, so the list shows what the log holds, not what the page hoped for. A
  token the tracker stops taking signs the page out with its reason.
- **Undo.** Only a tier change can be undone (`Mod+Z` or Undo): the undo is a new `tier_changed` record
  setting the old tier back, never a delete, and it is offered only while the item still has the tier the
  write set, and only once that change is back on the log, so it does not undo someone else's later change.
  A first tier on an item that had none has no Undo, and the activity line says so; a bulk Undo says how many
  changes it takes back. The rest cannot be, and the confirm step says
  why: no record takes back an acceptance, a rejected proposal stays rejected, a close cancels the item's
  open children (a reopened root goes back to Triage with them still cancelled), and an answer starts the
  work that resumes from it.
- **Multi-select.** `X` marks the focused item, as in Linear and GitHub; each list row also has a checkbox for the mouse, kept out of the Tab order so Tab still moves row to row,
  beside its link, and board cards say Selected in text. The bulk bar counts the marks and offers only what
  some of them allow, with the count it applies to ("Accept 2…"). It acts only on marks the view shows,
  so a search never hides what it changes. A bulk accept keeps each item's own tier unless one is picked.
  A bulk action is one call per item, in order, the activity line reports each refusal, and the marks
  clear once it is sent, as in GitHub. `Esc` clears the marks once nothing else is open.
- **Needs you.** A sidebar view (`?view=inbox`) of the items waiting on a person, each saying why from the
  fold's `needs` ("An agent asked a question", "A check failed"). The panel shows the same as a field, and an
  open question's text, options and default come from the question record.
- **Metrics.** A dialog of small tables, as in GitHub Insights and Linear: one section per question (time in
  each stage, throughput, rework, cost, supervision), a window picker shared by all of them, and units in the
  cells (`3h 20m`, `$0.50`, `1.7 per done item`). Throughput is a bar strip with one text summary as its name
  and a weekly table beside it, so the numbers are never only in colour. An empty window says nothing
  finished and shows a dash, never a zero average. Nothing is per person. Definitions: [flow-metrics.md](../flow-metrics.md).
- **Tokens.** `src/ui/tokens.css` holds every colour, space, type size and radius, for dark and light.
  Accent is KBL amber `#C86A1E` per [brand/story.md](../brand/story.md), with Inter and JetBrains Mono. Views
  use tokens only.
- **Shape.** Corners are small, and larger only on a larger surface: 2 px where two parts of one control meet, 4 px
  for a tag in a row, 6 px for controls and rows, 8 px for tiles and menus, 10 px for cards. Only what is round is
  round: a dot, a face, a meter. A button, field, chip or tab is never a pill. Shape also says what a control is
  doing: tabs and choices sit together as one control in parts, the chosen part takes its full corners and the
  accent, and a pressed control tightens at its corners. A selected row is filled and bold, with no stripe.
- **Motion.** None needed to understand anything; `prefers-reduced-motion` turns transitions off. Changes of colour
  and shape use Material 3's standard springs, without a bounce.

## The Artifacts tab

A feature's docs, the spec editor's views and the link queue live on the feature page's Artifacts tab
([spec editor](spec-editor.md), built in steps 4 to 11; its "What step N built" sections are the detail). What the
tab is today, where it is plainer than the design:

- **Docs by kind.** Linked docs are grouped under headings (Spec, Design, Component, API (OpenAPI), Data model (JSON
  Schema), Flowchart (Mermaid)), each with what ingest last read of it at the default branch's head (a count of operations,
  definitions, sections or bound steps) or the code a read failed with, its last save and the pull request it opened.
  Link and Unlink are offered to the feature's owner, a decider of its repo or an admin; anyone else sees the reason
  instead of the control.
- **The editor is a native text box,** not CodeMirror: one undo history (the box's own, which form changes are typed
  into), input methods and selection come free, and no dependency was added. Modes are Text, Form (models and APIs)
  and Preview, switched with `Mod+Alt+M`. `Mod+S` saves, `F8` goes to the next problem, `Esc` leaves the text box for
  the editor's heading, and Tab moves focus unless "Tab indents" is ticked, so the box is not a trap. Find is the
  browser's own. The text starts from a draft kept in the tab's `sessionStorage` or a file the person picks, since no
  route returns a doc's text; the header names the commit it is based on. Leaving or discarding with changes opens a
  confirm dialog on its safe button.
- **Markdown preview** comes from an in-tree parser (`src/doc-markdown.ts`) that returns nodes, never an HTML string:
  raw HTML shows as text, only `http`, `https`, `mailto` and repo paths link (a `javascript:` or `data:` link is dropped),
  an image is not fetched and shows its alt text, a web link shows its host,
  and bidi and zero-width characters show as visible marks and are listed as problems.
- **Forms** for JSON Schema models and OpenAPI files are native inputs with visible labels, built from the core's form
  functions in wasm; adding and removing rows are buttons. A change is a minimal text edit, and a node the form cannot
  patch says why and is edited in Text mode. Problems are a list with links to lines.
- **Margin** for Markdown kinds: each section's decisions with what replaced what, a Cover button for a flagged
  decision, and the spec file's open proposals at their section or under Not placed. Accept and Reject open the
  page's own decision panel.
- **Saving** opens GitHub to approve, with the draft kept for the way back; the page says saved, or the failure's
  reason (a conflict says to reload and save again). There is no three-way merge or conflict view yet.
- **Proposed links**: the analysis agent's proposals, open first, each with what it adds, the agent's reason and the
  docs it cites, and Accept off with the fold's own reason when an accept would be refused.
- **Flowcharts** in list form only: each flow doc's bound steps, the file each binds and the items that change it,
  with their status as a word and a mark. The diagram is not drawn (no Mermaid library), and the view says so; the
  editor's Preview lists a diagram's nodes and edges.
- **Code**: per repo the call graph in force or why the last read failed, the code links with Remove, the overlaps,
  a symbol search to link an item, and Show call graph, which draws the slice with the dependency graph's boxes and
  lists every call path in words under it.

The palette has every editor command ("Save artifact as pull request", "Show problems", "Discard draft", "Link
artifact") and the tab's views ("Show proposed links", "Show flowcharts"). The browser check runs axe, in both themes, on the
tab, the editor's text and preview, its leave guard, the margin, the proposed links, the flowcharts, a flow's
preview, the code section and the slice, and checks that Esc and Tab leave the text box. That was the TypeScript
page's check; the app's (`app/check/browser.mjs`) runs axe on every view and every doc form of its fixture in both
themes, and saves a shot of each.

## Nielsen's heuristics

| Heuristic | Status |
| --- | --- |
| Visibility of system status | Met: live status line (Reading history, Live, Disconnected and retrying in N s, Stopped), counts per stage, skeleton rows while loading. |
| Match with the real world | Met: stage names from the tracker, upstream ids as written upstream. |
| User control and freedom | Met: `Esc` closes or clears everywhere, the address restores views, Clear filters and All work reset the view, a tier change has Undo, and every write the log cannot take back has a confirm step with Cancel. |
| Consistency and standards | Met: Linear/GitHub keys, native `<dialog>`, one shortcut map. |
| Error prevention | Met: actions the fold would refuse are not offered, accept, reject and close ask to confirm and say they cannot be undone, an answer is checked before it is sent, an undo is refused if the tier changed since, and a taken view name is refused. |
| Recognition rather than recall | Met: palette lists every command with its key; `?` lists all keys. |
| Flexibility and efficiency | Met: keys for every action, palette search by id or title, filters by value from the palette, saved views, `X` and bulk actions. |
| Aesthetic and minimalist design | Met: one list, one panel, no chrome beyond the nav. |
| Help users recover from errors | Met: stopped state names the cause, and the next step where the cause backs one (a new sign-in link, or Reload); no-match offers Clear; a refused write shows the tracker's reason and code, and a rejected token offers Sign in. |
| Help and documentation | Met: `?` overlay, README Keys table. |

## WCAG 2.2 AA

`app/check/browser.mjs` runs axe-core (WCAG 2.0 to 2.2 A/AA rules and best practice) on every view and every doc
form of the app's fixture, in both themes, under the image's own Content-Security-Policy. It fails CI on a serious
or critical violation, a policy refusal, a page error or an id used twice.

- **Contrast tokens** (`app/src/contrast.rs`, part of `cargo test`) computes the contrast of every text colour on
  every surface and of the focus ring and control edges, from `app/assets/tokens.css`, in both themes. Text must
  reach 4.5:1 and edges and the ring 3:1. It is exact where axe samples rendered pixels, and a translucent edge is
  composited over its surface first.
- **Performance budget**, below.

The TypeScript page's browser check also walked the page with Tab, checked that every stop was on screen with a
focus indicator, and checked its landmarks and live regions. The app's check does not do those yet.

### Performance budget

A log of 10,000 items is folded by the crate the app folds with (`wasm/tests/budget.rs`, part of
`cargo test --workspace`), and CI fails when a measure is over.

| Measure | Budget |
| --- | --- |
| Fold of 10,000 items plus reading them back | Per-record cost under 4x that of a 1000-item fold |
| The flow of 10,000 items as JSON | 250 ms |
| Layout of 200 items and 1000 links | 150 ms |

A debug build gets six times each time budget. The TypeScript page's browser check also timed the fold while the
page loaded, the first list row on screen and going live with the whole log; the app's check does not time the
page yet.

| Criterion | Status |
| --- | --- |
| 1.1.1 Non-text content | Met: the mark is decorative (`aria-hidden`), every control has a name. |
| 1.3.1 Info and relationships | Met: nav/main/aside landmarks, headed stage groups, listbox roles in the palette. |
| 1.4.1 Use of colour | Met: stage is a heading, never colour alone. |
| 1.4.3 / 1.4.11 Contrast | Met: axe passes both themes, and the token test holds text to 4.5:1 and the focus ring and control edges to 3:1. |
| 1.4.10 Reflow | Met: one column at 390 px with no horizontal scroll; board columns stack. On wide screens the board scrolls sideways inside its own area, as two-dimensional content may. |
| 1.4.12 Text spacing | Met: no fixed-height text boxes. |
| 2.1.1 Keyboard, 2.1.2 No trap | Met: everything by keyboard; dialogs close on `Esc` and give focus back. |
| 2.1.4 Character key shortcuts | Met: single-letter keys only act when focus is not in a field. Remapping is deferred to settings (phase 4). |
| 2.4.1 Bypass blocks | Met: skip link is the first Tab stop. |
| 2.4.3 Focus order | Met: focus stays on its row or card when records arrive, follows a card a record moves to another column, and when a record or filter takes the focused item away, moves to its neighbour (same column first on the board) or to the work list, never the body; each is announced. `V` keeps it on the selected item. Opening an item moves focus into the panel and `Esc` returns it to the row. Dialogs return focus to where it was; after a saved-view rename it is on that view's Edit, after a delete on the next view or Save view. The open phone drawer keeps focus inside it. The browser check covers each. |
| 2.4.7 Focus visible | Met: visible amber focus ring on every control. |
| 2.4.11 Focus not obscured | Met: the panel sits beside the list, never over the focused row. Below 720 px it sits under the list, and opening an item scrolls it into view. |
| 2.5.8 Target size | Met: controls at least 24 px (`--target-min`). |
| 3.2.6 Consistent help | Met: Shortcuts and Commands sit in the sidebar on every view; below 720 px the sidebar opens from the Menu button, in the same place on every view. |
| 3.3.1 Error identification | Met: a missing token, a token the tracker refuses, an empty answer and a missing or taken view name are each named in text next to the field, which is `aria-invalid` and gets the focus. A refused write is named with the tracker's reason. |
| 3.3.2 Labels or instructions | Met: every field has a visible label; the token field says where the token comes from and where it is sent, the answer form says it cannot be undone. |
| 3.3.3 Error suggestion | Met: each message says what to do ("Pick an option, or write an answer", "Keep the answer under 4 KiB", "open the page with ?team= naming one"). |
| 3.3.4 Error prevention | Met: accept, reject and close open a confirm dialog that lists the items, says what the write does and that it cannot be undone, opening on its first field, or on Cancel when it has none, so a stray Enter cannot send it; a tier change on an item that had a tier can be undone, and Undo names how many changes it takes back. Setting a first tier is not confirmed, since it is not a loss, and the activity line says it has no Undo because no record removes a tier. A confirm checks each item again when it is sent, so one someone else changed meanwhile is refused unsent with the reason. |
| 3.3.7 Redundant entry | Met: the panel and a confirm start from the item's recorded tier, or the tier triage proposed, and show no tier when neither is recorded. An accept left at that tier sends none, so the fold keeps it. The token is asked once per tab. |
| 3.3.8 Accessible authentication | Met: the token field allows paste and password managers; no puzzle or transcription. |
| 4.1.2 Name, role, value | Met: combobox with `aria-activedescendant`, `aria-current` on nav. |
| 4.1.3 Status messages | Met: status line is a polite live region; stopped is `role=alert`. |

## Code organization

- `src/main.ts` is the only place that talks to the gateway; it dispatches to the store in `src/state.ts`.
- Pure logic (`keys.ts`, `palette.ts`, `list.ts`, `state.ts`, `views.ts`) has no DOM and is unit tested in `test/`.
- Views in `src/ui/` render from a state snapshot and send actions back. `dom.ts` builds elements and never
  parses HTML, since titles come from upstream issues.
- `check/browser.mjs` is the end-to-end check; `check/fixture.mjs` is the log it serves.

## Plan

Each phase is one PR.

1. **Shell and reading** (done): tokens, shell, stage-grouped list, panel, palette, `?`, states, the browser
   check in CI, and the bundling fix.
2. **Board and views** (done): board view with `V` to switch, filters by source, tier and repo, saved views in
   the address and sidebar, density setting, and the Menu button below 720 px.
3. **Writes** (done): accept, reject, tier, close and answer through the tracker's person routes with the
   viewer's token, multi-select with bulk actions, undo for tier changes, the Needs you inbox, and the
   3.3.x form criteria. Claim stays with agents, since the fold refuses it from a person.
4. **Spend and settings**: spend per root, tier, repo and model (done, [#219](https://github.com/GetFelix/KBL/issues/219): a
   dialog from the sidebar or the palette, read from the fold), settings with shortcut remapping.
