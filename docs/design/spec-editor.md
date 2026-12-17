# Spec editor

Design for the Spec editor milestone (0.5.0), which merges four issues: the editor and modeler views
([#557](https://github.com/GetFelix/KBL/issues/557)), artifacts and derived dependencies
([#562](https://github.com/GetFelix/KBL/issues/562)), the dependency graph
([#563](https://github.com/GetFelix/KBL/issues/563)) and the analysis agent with flows and a call graph
([#564](https://github.com/GetFelix/KBL/issues/564)). Status: built in steps 1 to 12 ([#581](https://github.com/GetFelix/KBL/issues/581)
to [#592](https://github.com/GetFelix/KBL/issues/592)), with no drawn Mermaid diagram, no CodeMirror and no three-way
merge. The design below is what was planned; each "What step N built" section under
[Implementation issues](#implementation-issues) says where the build differs, and there the code is the source. It
builds on [feature spaces](feature-spaces.md), which v0.4.0 ships first.

A feature's spec, API files and data models live in the repo, and today a person edits them in an editor and a pull
request that KBL never sees. Nobody can tell from KBL which item changes which file, which item must wait for which, or
whether the spec says what the rulings decided. This page designs a place to edit those files inside KBL, saved as pull
requests, and a set of views over them: a dependency graph, flowcharts and a call graph.

The tracker still runs no model. Everything below is a fold over records, a parse of a file, or claimable agent work
that a person decides on.

## Decisions

Decided before this page was written, and the design works inside them:

1. v0.4.0 ships first. This is 0.5.0, built step by step, and tracked in KBL itself.
2. Artifacts are repo files, edited in KBL and saved as pull requests through the source's grant, as the signed-in
   person. No artifact text goes in the log (the rule of #557).
3. APIs and endpoints are OpenAPI files, and data models are JSON Schema files. Both are edited through structured
   forms (paths, methods, parameters, request and response bodies; model fields, types, required, references) with
   validation and a live preview. Specs and designs are Markdown. KBL derives typed links from content (an endpoint
   returns or accepts a model, a model references a model) and lets people add typed links (a component uses an API,
   a design covers a component).
4. Three visualizations. A dependency graph of a feature's items (#563) with live status, blockers, the critical path
   and derived or proposed edges. Flowcharts: Mermaid files in the repo, rendered, and written in the editor or
   produced by the analysis agent as a pull request. A call graph, read from a deterministic per-commit index such as
   rust-analyzer or SCIP produced in CI, and never computed by a model.
5. KBL never calls a model. Analysis (triage, flows, proposed links and dependencies) is claimable agent work, decided
   like rulings. Nothing ranks people.

Decided on review of this page:

- Flowcharts use the real Mermaid library, bundled with the dashboard (no CDN) and added through the CI lockfile
  refresh, not an in-tree subset. Step 10 opens with a spike, and the fallback is rendering to SVG in CI. (Not built:
  adding the library waits on the repo owner, so flows have a list form only. See [What step 10 built](#what-step-10-built).)
- Kept as written below: the doc and "Artifact" naming, disabled controls with a reason, links from the default branch
  only, the App's Contents and Pull requests write permission with ingest's tokens narrowed to read, and format 31.

Decided in this design, because the issues left them open:

- Records and the API call a repo file a **doc**, and the dashboard says "Artifact". The payload store
  ([`core/src/artifact.rs`](../../core/src/artifact.rs)) keeps its name. The word differs on purpose, as `ruling` and
  "Decision" do in feature spaces.
- A control the person may not use stays visible and disabled with the reason, as on the feature page. It does not
  disappear. This is how "no grant, no save button" is read.
- Content is never derived from a pull request head. Derived links and dependencies come only from a doc as read at a
  commit on the default branch, so a branch cannot hold other people's work back.

## Terms

- **Doc:** a repo file linked to a feature. It has a kind: `spec`, `design` and `component` (Markdown), `api`
  (OpenAPI 3.x, YAML or JSON), `model` (JSON Schema 2020-12, JSON or YAML) and `flow` (Mermaid).
- **Doc read:** ingest's record of a doc at a default-branch commit: a bounded summary of what the file defines and
  refers to. The fold works from summaries and never sees file text.
- **Rel:** a typed link between two docs. Either a person added it, or the fold derived it from two doc reads.
- **Edge:** "item A must finish before item B". Three kinds: **hard** (the existing `depends_on`, or one a person
  confirmed), **derived** (from docs or code, with a reason) and **proposed** (an agent's suggestion, binding nothing).
- **Analysis item:** a claimable item that asks an agent to map a feature's docs, edges and code.
- **Save:** one write of an edited doc as a commit on a pull request, made as the person.

## What it looks like

```mermaid
flowchart LR
  P[Person in the dashboard] -->|edit, validate, preview| E[Editor]
  E -->|save: text by hash, no log text| T[Tracker]
  T -->|doc_save_requested, doc_saved| L[(work.events)]
  T -->|commit and PR as the person| G[Source repo]
  G -->|merge to default branch| I[Ingest]
  I -->|doc_read: bounded summary| L
  L -->|fold: rels, derived edges| V[Graph, flows, call graph, light]
  A[Analysis agent] -->|proposals, flow PRs| L
  CI[CI call-graph job] -->|index per commit| I
```

The repo stays the source of truth. The log holds links, summaries, proposals and the fact that a save happened, never
a doc's text. The save text waits in the tracker's memory for one save and is never stored (see
[Saving as a pull request](#saving-as-a-pull-request)).

## Records

All records go on the team's `work.events` and need one new format. A tracker that does not know the format refuses
to start on the log ([upgrades.md](../upgrades.md#formats)), and old logs are unchanged: a team that never links a doc
has none of these records. Format 31 is the next number if v0.4.0 raises none. Like format 30 for feature spaces, one
format covers every record of the release, so a record added by a later step of this milestone joins it until it
ships. A release that has shipped never gains a record, and a later one takes the next format.

Step 2 built the doc, rel, item-link, edge, dismissal and analysis-request records, in format 31. They differ from the
table in these ways, and the code is the source: the feature is `item` on the records about a feature, as on every
feature record, and the doc kind is `doc_kind`, because `kind` names the record. `doc_linked` is numbered `a` from 1 and never reused, as is `doc_rel_added`'s `l`. The fold
derives over the items that link a doc and reads whether an item is finished when it holds or draws an edge, so
closing an item does not re-derive. `analysis_requested` only counted the ask until step 9 added the `analysis` kind and the proposal records (see [What step 9 built](#what-step-9-built)).
The doc-read half of condition 9 is set by `doc_read`, which step 3 builds. A failed read keeps the last good summary and the last error, so the light stays red until a later read succeeds; `not_found` clears the summary because a deleted file stops asserting rels. The error also records the commit it was read at, so ingest reads a file once per commit, not once per poll.

Optional fields default to today's behaviour: `ruling_proposed` and a person's propose route gain an optional
`section`, and a record written without it is byte for byte what it was.

| Record | Fields | Written by |
|---|---|---|
| `doc_linked` | `a` (number), `feature`, `kind`, `repo`, `path` (at most 256 bytes each), `title` (at most 120). At most 60 per feature. A path is plain segments, never `..` or absolute | Owner, decider, or an accepted analysis proposal |
| `doc_unlinked` | `a` | Owner or decider |
| `doc_rel_added`, `doc_rel_removed` | `l`, `from`, `to`, `rel`: `uses`, `accepts`, `returns`, `references` or `covers`. At most 300 by hand per feature | Triager or above |
| `doc_read` | `a`, `commit`, `digest` of the file's bytes, `bytes`, and either `summary` (below) or `error` (a code: `too_large`, `not_text`, `bad_syntax`, `too_deep`, `unsupported_version`) | Ingest only |
| `item_doc_linked`, `item_doc_unlinked` | `item`, `a`, `role` (`changes` or `reads`), optional `section` (at most 128 bytes: a heading slug or a JSON pointer). At most 10 per item, 1000 per feature | Triager or above, or an accepted proposal |
| `dependency_dismissed`, `dependency_restored` | `item`, `on`. Dismisses a derived edge. At most 200 live per feature | Triager or above |
| `edge_added`, `edge_removed` | `item`, `on`, and `why` (at most 200 bytes) on add. A hard edge a person adds or removes | Triager or above |
| `analysis_requested` | `feature`. Opens an `analysis` item if none is open | Owner, decider, or triager |
| `analysis_proposed` | `q`, `what` (`edge`, `doc`, `doc_rel`, `item_doc` or `item_code`), the fields of the thing proposed, `reason` (at most 200 bytes), `docs` (the docs it rests on, at most 4). The proposer and attempt are the record's `by` and the claim | An agent holding an `analysis` item under the feature |
| `analysis_accepted`, `analysis_rejected` | `q`, and `reason` (at most 1 KiB) on reject | Triager or above |
| `code_index_read` | `repo`, `commit`, `digest`, `symbols`, `edges` (counts), or `error` | Ingest only |
| `item_code_linked`, `item_code_unlinked` | `item`, `repo`, `symbol` (at most 256 bytes). At most 50 per item, 1000 per feature | Triager or above, or an accepted proposal |
| `code_analysis_read` | `feature`, `index` (a digest), `links_version`, `edges` and `overlaps` (item pairs, at most 100 each), `slice` (a digest) | Ingest only |
| `doc_save_requested` | `request`, `a`, `base` (the commit the editor opened), `digest` of the text, `mode`: `new_pr` or `update_pr`. The person is the record's `by` | The tracker, as the person, once GitHub gave the person's token: triager or above |
| `doc_saved`, `doc_save_failed` | `request`, and `pr` (a URL, at most 512 bytes) with `head`, or `why` (at most 1 KiB) and `code`: `conflict`, `no_access`, `no_grant`, `expired`, `refused` | The tracker only, as it ends the save |

`summary` in a `doc_read` is the only content that reaches the log, and it is capped, so one doc cannot flood the
fold:

| Doc kind | Summary |
|---|---|
| `api` | `ops`: at most 200 of `{key: "GET /orders/{id}", accepts: [refs], returns: [refs]}`, where a ref is a repo-relative path and optional pointer, at most 8 per side. Operation keys are at most 128 bytes |
| `model` | `defs`: at most 200 definition names. `refs`: at most 200 `{from, to}` references to other files, `from` a pointer in this file |
| `spec`, `design`, `component` | `sections`: at most 200 heading slugs, and `covers`: the ruling numbers named by `kbl` markers (see [Rulings in the spec](#modeler-views)) |
| `flow` | `nodes`: at most 200 `{id, doc, section}` bindings from `%% kbl` comment lines (see [Flowcharts](#flowcharts)) |

Everything a summary holds is computed by one pure function in `kbl-core`. Ingest calls it to write the record, and the
dashboard calls the same function through wasm to preview an unsaved edit, so preview and fold agree. A `doc_read` is
only accepted for a linked doc, at a commit ingest says is on the default branch, and a newer one replaces the older
for that doc.

### Routes

All person routes take the usual `request_key` and run the permission check before the append, so a refused call writes
nothing. Each sits at `/v1/work/features/docs/...` and the same path under a team.

| Route | Record | Who |
|---|---|---|
| `POST .../docs/link`, `.../unlink` | `doc_linked`, `doc_unlinked` | Owner, decider |
| `POST .../docs/rel`, `.../docs/rel/remove` | `doc_rel_added`, `doc_rel_removed` | Triager or above |
| `POST .../docs/items`, `.../docs/items/remove` | `item_doc_linked`, `item_doc_unlinked` | Triager or above |
| `POST .../edges/add`, `.../edges/remove` | `edge_added`, `edge_removed` | Triager or above |
| `POST .../edges/dismiss`, `.../edges/restore` | `dependency_dismissed`, `dependency_restored` | Triager or above |
| `POST .../analysis/request` | `analysis_requested` | Owner, decider, triager |
| `POST .../analysis/accept`, `.../analysis/reject` | `analysis_accepted`, `analysis_rejected` | Triager or above |
| `POST .../docs/save` `{doc, base, text, mode}` | None yet: keeps the text in memory and answers GitHub's authorize URL. `doc_save_requested` is written by the callback | Triager or above |
| `POST .../docs/get` `{feature}` | None. Docs, rels (by hand and derived), item links, edges with reasons, proposals | Any person of the team |
| `POST .../docs/text` `{feature, doc}` | None. The doc's text at the commit of its last read, from the copy ingest stored | Any person of the team |

`/v1/work/records` stays an org admin's for every doc kind except `doc_read`: the fold cannot tell an owner or decider from another person, so people use these routes. `doc_read` is the tracker's actor only, so a person's generic record is refused by the fold as well.
| `POST /v1/ingest/records` | `doc_read`, `code_index_read`, `code_analysis_read` | Ingest token, these three kinds only. `doc_saved` and `doc_save_failed` are the tracker's own, written as it ends a save |
| `POST /v1/ingest/docs` `{text}` | None. Stores a copy of a doc's text under `doc:<digest>`, only when an open feature's last read names that digest | Ingest token |

Agent tools in `kbl-mcp`: `work_propose_link` (`{what, ...fields, reason, docs}`, writes `analysis_proposed` as the
agent) and `work_docs` (read only: the feature's docs with their summaries, the item links and the code index digest,
for the held `analysis` item). There is no agent tool to link, accept or save, and the fold takes those kinds from a
person's token only. Person MCP tools get `feature_docs`, which reads what `docs/get` reads and cuts it the way
`feature_status` does.

## Derived links and dependencies

Everything here is a fold, so a replay gives the same answer, and each derived thing carries the reason a person sees.

**Derived rels.** For each `api` doc, an operation's `accepts` or `returns` ref that resolves to another linked doc
(path match, after resolving relative to the doc's own directory) is a rel `accepts` or `returns` from the api doc to
that doc. For each `model` doc, a `refs` entry that resolves to another linked doc is `references`. A ref to a path that
is not a linked doc makes no rel. The page lists it as "unlinked reference" with a button that links the file. Nothing
fetches a URL, and a ref outside the repo or past 8 hops of the same chain is ignored.

**Derived edges.** An edge "B waits for A" follows when A and B are different open items under the feature and one of
two rules holds:

1. *Same doc.* A links a doc X with role `changes`, and B links X with role `reads`.
2. *One hop.* A links X with `changes`, B links Y with `changes` or `reads`, and Y depends on X through a rel.

A rel makes `from` depend on `to` for `uses`, `accepts`, `returns` and `references`, and `to` depend on `from` for
`covers` (the design comes first). Two items that both `change` one doc get no edge. They get an **overlap** flag
instead, because ordering them is a person's call. Only one hop is derived: longer chains arrive through the items'
own edges, so a rule never explodes.

The result is the edge set `E = hard ∪ derived`, built in a fixed order so replays agree:

1. Hard edges first, in the order of their records.
2. Then derived edges, sorted by `(B, A, rule)`, skipping any dismissed pair.
3. A derived edge that would close a cycle with the edges already placed is **skipped**, and the page lists it as
   "not applied: would make a cycle with gh-1204".
4. At most 20 derived edges per item. The ones after that, in the same order, are **omitted** and counted.

An applied derived edge holds work back exactly as `depends_on` does: B stays Blocked until A is done, or closed as
dropped by a person. Like a ruling change, it never takes away a claim already held. A person can dismiss a derived
edge, and the dismissal is a record naming the pair. It stays dismissed until restored, even if the reason changes.

Bounds, so the fold stays cheap: 200 items, 60 docs, 600 rels, 1000 item-doc links per feature give at most 4000
derived edges before the per-item cap, and the work is a join over those, linear in the links. A skipped or omitted
edge turns the light red, since the order is then not what the docs say and a person should look (new condition 9
under [The light](#the-light)).

**Proposed and confirmed edges.** An agent's `analysis_proposed` of kind `edge` binds nothing. A person accepts it,
and the fold then adds a hard edge naming the proposal, or rejects it. A proposal that matches a derived edge is
accepted by the fold itself and shown as confirmed. A hard edge that would make a cycle is refused at the record
(`409` `would_cycle`), also at accept time, so a proposal that was fine when made can still be refused later, and that
writes nothing. A wrong hard edge is visible in the item's panel with who added it, and `edge_removed` takes it out.

**Ordering the ready set.** Deterministic, in `kbl-core`, never by a model and never by who is working:

1. Items that unblock the most downstream open items (counting through hard and derived edges) first.
2. Then the item on the longest chain of unfinished work.
3. Then by item id.

The critical path is the longest chain of unfinished items, each item weighing one. There are no estimates, so nothing
here reads a person's speed. Ties break by item id.

## The dependency graph

This ships first, on today's `depends_on` edges alone (step 1), and gains derived and proposed edges when the records
land.

- **Nodes** are the feature's items. **Layout** is layered, left to right, so what can start is on the left: each item
  takes the length of the longest chain behind it as its column, a few barycenter sweeps order each column, and
  spacing is fixed. It lives in `kbl-core` and runs in wasm, so the tests and the budget can see it.
- **Status** comes from the fold: ready, held (by whom, a recorded field), blocked, done, stale, failed. A label and an
  icon carry it, never colour alone.
- **Edges** are drawn by kind: solid for hard, solid with a small mark for derived, dashed for proposed. A derived edge
  shows its reason on focus and hover.
- **Blockers.** An item that holds others back is outlined and shows how many it holds. Selecting a blocked item
  highlights the chain back to what holds it. The critical path is outlined.
- **Layers.** An optional artifact layer adds docs as a second kind of node, joined to the items that link them, and
  the code layer adds the symbols of a call-graph slice.
- **Interaction.** Enter opens the item. Filters: status, doc, blocked only, critical path only. Pan and zoom with
  `+`, `-`, `0` and arrow keys, and fit to view. The address keeps view, filters and selection (`?view=features&feature=<id>&tab=graph&status=blocked`).
- **List form.** The same data as a list grouped Ready, Blocked, Held and Done, each blocked row saying "waits for
  gh-1204 (derived: gh-1204 changes orders.openapi.yaml, which this item reads)". A toggle switches views, and a
  screen reader starts on the list. Both are drawn from one structure, so they cannot disagree.

**Performance.** One feature is at most 200 items, plus 60 docs when the doc layer is on, so at most 260 nodes and, at
the caps above, a few thousand edges. The bounds that keep it responsive:

| Measure | Bound |
|---|---|
| Layout of 200 items and 1000 edges, in wasm | Under 50 ms on a developer machine and under 150 ms on a CI runner. `wasm/tests/budget.rs` fails over it |
| Re-layout on a status change | None. A status change restyles the node. Only a change to the nodes or edges lays out again, and it starts from the previous column order so nodes do not jump |
| Nodes drawn | Over 80 visible, finished subtrees collapse to one node with a count. A click expands them |
| Edges drawn | At most 2000. Over that the view says how many it left out and the list still has all of them |
| Rendering | SVG elements built by Dioxus, one per node and edge, updated in place by item id |

If the layout budget is missed, the same function moves into a worker. It takes and returns plain structures, so it can
move without a rewrite.

## The editor

A person opens a feature, picks the **Artifacts** tab, and sees its docs grouped by kind, with a state beside each: at
the published commit, at the head of an open pull request, or modified here and not saved. Opening a doc shows the
editor.

```text
 Features / Retention windows / Artifacts                       [ Text | Form | Preview ]
 ---------------------------------------------------------------------------------------
 Docs                   openapi/retention.yaml      @ 7c1e9a4 (default branch)   saved: no
  spec                  paths:                                  GET /windows        200 -> Window
   docs/retention.md      /windows:                             POST /windows       201 -> Window
  api                       get:                                                      
   retention.yaml *         summary: List windows               Problems (1)
  model                     responses:                          line 14: $ref models/window.json
   window.schema.json         '200':                              is not a linked doc [ Link it ]
  flow
   retention.mmd        [ Save as pull request... ]  Mod+S      [ Discard draft ]
```

**What it opens.** The text published at the commit ingest last read at the default branch's head (see
[Opening the text](#opening-the-text)), unless the person has a draft kept in the tab for that commit, which wins.
The header names the commit. A save goes on top of the person's own open pull request when there is one, and
otherwise on that commit.

**The Spec tab.** The feature page has a Spec tab between Overview and Graph (`?feature=<id>&tab=spec`), and the
Overview's Spec card has "Edit the spec", which opens it. The tab is the spec file's editor with its margin beside it,
so a decision and the text it belongs in are on one screen. Other artifacts still open from the Artifacts tab. A spec
that is not linked as an artifact yet shows why, with the link action, since the editor saves only a linked file.

**The margin follows the caret.** The section the caret is in is marked in the margin and named at its top, and Cover
writes under it unless the person picks another section; moving the caret to another section drops the pick. In the
spec file each open proposal also offers **Accept and write it here**: it opens the feature page's own decision panel,
and once the tracker has committed the decision, its text goes at the end of the proposal's section (or the caret's,
when the proposal names none in this text) with a blank line around it, and its number goes into that section's
marker. Each is one edit in the text box's history, so Undo takes it out, and nothing is saved until the person saves.

**Three modes over one buffer.** *Text* is the file. *Form* is a structured editor for `api` and `model` docs (see
[Structured forms](#structured-forms)). *Preview* is a rendered view and sits beside Text or Form when the screen is
wide. The text buffer is the single truth. A form change is a text edit applied to the buffer, so one undo history
covers typing and forms, and the form never holds state the file does not.

**Keys.** They come from `src/keys.ts` like every other key, so the `?` overlay and the palette show them. In the
editor: `Mod+S` save, `Mod+Alt+M` toggle modes, `F8` next problem; undo, redo and find are the text box's and the
browser's own. `Mod+K` stays the palette, and the editor does not bind it. `Esc` leaves the text box for the editor's
heading, and Tab moves focus on unless the person ticks "Tab indents", so the editor is not a trap. Everything the page
offers is also in the palette: "Save artifact as pull request", "Discard draft", "Link artifact", "Show problems".

**Conflicts with upstream commits.** The editor records the commit it opened (`base`). Nothing is overwritten
silently, including when the new head arrives while a save is in flight: the tracker commits only on the head it was
told and moves a branch only unforced, so a moved head is a `conflict`, the draft stays in the tab, and the page says to
reload and save again. The planned three-way merge in wasm, with a two-column view of the hunks, is not built.

**Drafts.** An unsaved buffer is kept in the browser's `localStorage`, keyed by tracker origin, feature, person, doc and
`base`, so closing the tab or reloading does not lose it ([KBL builds KBL](kbl-builds-kbl.md#walkthrough-specify-project-scoped-agent-pools),
step 13). It goes when the text matches what was opened, when the person discards it, or when anyone signs out of the
page, which clears every draft. Leaving with unsaved changes asks first, and the guard is a confirm dialog like the
other destructive ones, opening on Cancel. A draft kept under an older base, from before ingest read a newer commit, is
not restored on its own: saving it would replace the file and undo what changed since. The editor offers it with that
said, a link to GitHub's comparison of the two commits, Restore and Discard. The editor labels where the text stands:
**Draft in this browser**, **Save pending**, **PR open**, **PR merged**, **PR closed** or **Published at** the commit
ingest last read. Ingest reads the pull request a doc was last saved to (`doc_pr_read`, format 42), so a merged pull
request reads **PR merged** until ingest has read the default branch after the merge, and one closed without merging
reads **PR closed**, with a Save that opens a new pull request. Below format 42 the editor cannot tell and says
**PR open** until the head is read.

**Publishing a merged spec change.** Once ingest has read a spec commit that no publish names yet, the Spec section's
action reads **Publish** and the commit's short id, and the dialog opens on that commit with the decisions its
`kbl` markers cover ticked. The person checks the ticks and publishes: one press after the review, where before they
copied the merge commit from GitHub. A commit typed in replaces it, and the ticks follow the commit typed.

**Accessibility.** Checked by the dashboard's browser check like every view:
- Every control has a name and a visible focus ring, and targets are at least 24 px.
- Validation problems are a list with links to lines. A change in the count is announced politely, and an error does
  not move focus.
- Forms are native inputs with visible labels. Adding and removing rows are buttons. There are no drag handles and no
  hover-only controls.
- The preview is read only and not live. State changes (saved, conflict, merged) go to the polite announcer.
- Motion stops under `prefers-reduced-motion`, and nothing is shown by colour alone.

### Opening the text

Ingest already reads each linked doc at the default branch's head and records the read as `doc_read` with the
commit, the digest and a summary. After a good read it also posts the text to `POST /v1/ingest/docs`, and the tracker
keeps it under `doc:<digest>`, the same way spec copies are kept under `spec:<digest>`. The tracker takes a copy only
when an open feature's last read of some doc names that digest, so the route stores nothing the log did not ask for,
and the size limit is the read's own 256 KiB. The copy is sent after the record, so the gate holds when the copy
lands. A copy that fails to land is logged by ingest and comes again with the next read, which any new commit on the
default branch starts.

`POST .../docs/text` `{feature, doc}` answers `{doc, commit, digest, text}` for any person of the team. The tracker
hashes the copy again before it answers and refuses with `no_copy` when the copy is missing or does not match, and
with `not_read` when the doc has no good read. The editor takes the text only when `commit` is the commit it is
based on, so a draft, a save and the base always agree; when ingest has read a newer commit since the page loaded,
the editor says so and keeps what it has. A draft kept in the tab for the same base wins over the published text.

The editor wraps long lines by default, with a toggle, and numbers lines in a gutter. The numbers are drawn by a
copy of the text behind the transparent text box, one block per line, so a wrapped line keeps one number and the
gutter scrolls with the text. The line the caret is on shows beside the toggle, and a problem's link scrolls its line
near the top of the box.

The TypeScript dashboard still opens a draft or a file; the Dioxus app is the one that opens the published text.

## Structured forms

Both file types are edited through forms that write minimal text edits, so a save changes only what the person
touched and the pull request diff stays small and reviewable.

- **JSON Schema model forms.** Fields (name, type, description), `required`, `enum`, `items`, `format`, `$ref` to a
  linked model (a picker of linked docs and their `defs`), and `oneOf`, `anyOf` and `allOf` as lists of subschemas.
  Preview: a table of fields and a small reference graph of the model and what it references, drawn by the graph
  layout.
- **OpenAPI forms.** Paths, methods, parameters (name, in, required, schema), request body, responses by status, each
  with a schema that is inline or a `$ref` to a model file. Servers, security and webhooks are shown and kept, but
  not edited. Preview: the endpoint list as a table with each operation's accepted and returned models linked.
- **Validation** is a bounded validator in `kbl-core` for the part of OpenAPI 3.x and JSON Schema 2020-12 the forms
  edit. It reports a JSON pointer, a line, and a message. A keyword it does not edit is kept as written and marked "not
  editable here". It is not a full meta-schema engine, and a file that it passes can still fail a stricter tool, so
  the page says "checked for the fields this editor edits". CI in the repo is where full checks belong.
- **Text edits, not rewrites.** The parser keeps source spans. A scalar change replaces its span, an added or removed
  entry inserts or deletes a whole node with matching indentation, and comments, key order and quoting elsewhere are
  untouched. A node the form cannot patch safely (a YAML anchor or alias, a merge key, a flow-style node it must
  restructure) is read only in the form with the reason shown, and Text mode edits it.
- **Parse limits.** A doc over 256 KiB is not parsed. Nesting over 64 levels or more than 50,000 nodes stops the
  parse with `too_deep` or `too_large`. A YAML alias is never expanded, so a billion-laughs file stays the size it is
  (the plan's cap at 10 times the file's node count is not needed).

## Rendering libraries

Every library is bundled by the build and served from the dashboard's own origin. The CSP is
`default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:`, with no inline
styles, no `eval` and no remote scripts, and the browser check fails on any violation. Rust crates enter through
Cargo and the wasm build. npm packages would enter through a lockfile PR, because npmjs is not reachable from some
build machines, pinned to exact versions, with `npm audit` and license checks on the PR. Adding any dependency is the
repo owner's decision, and the milestone shipped without one: every row below is what was built, and the plan's
choice is kept beside it.

| Need | Built | Planned, not built |
|---|---|---|
| Markdown | A bounded in-tree parser in the dashboard (`app/src/logic/markdown.rs`) that returns a typed node list, not HTML. The page builds Dioxus elements and text nodes from it, so there is no HTML string to sanitize and no `innerHTML`. Raw HTML in a doc is shown as text. The summary ingest writes reads Markdown with the core's own outline (`kbl_core::spec_marks`) | `pulldown-cmark` in the wasm build |
| Text editor | A native `textarea`: its own undo history (form changes are typed into it), input methods, selection and accessibility, under the same CSP with no spike | CodeMirror 6 in a lazily loaded chunk |
| YAML and JSON with spans | `yaml-rust2` events placed by line and column, and an in-tree JSON scanner with spans (`core/src/model_form/spans.rs`), in one crate that ingest and the wasm share | A YAML parser such as `saphyr` |
| Diff and merge | An in-tree line diff for the spec commit diff (`kbl_core::spec_marks::diff`). No three-way merge: a moved head is a `conflict` and the draft stays in the tab | `similar` with an in-tree three-way merge and a conflict view |
| Graph layout | In-tree layered layout in `kbl-core`, held to its time bound by `check/budget.mjs` | As built |
| Mermaid | Not drawn. An in-tree reader (`kbl_core::flow::read`) lists a diagram's nodes, edges and messages as text, and the `%% kbl` bindings are read by the summary function, so flows have a list form and a live overlay with no library | The Mermaid library in a lazy chunk with `securityLevel: 'strict'`, or SVG rendered in CI |
| SVG output | SVG elements built by Dioxus, with presentation classes from the stylesheet, for the dependency graph, a model's reference graph and the call-graph slice | As built |

Net new browser dependencies: none. The wasm grows with the summary, form and flow code only.

## Saving as a pull request

```mermaid
sequenceDiagram
  participant D as Dashboard
  participant T as Tracker
  participant L as work.events
  participant G as GitHub
  D->>T: POST docs/save (text, base, mode)
  T->>T: check, keep the text in memory (10 min), draw state, PKCE verifier and a binding cookie
  T-->>D: GitHub's authorize URL
  D->>G: person authorizes the App (user flow)
  G-->>T: callback with code and state, in the same browser
  T->>G: exchange the code for the person's user token
  T->>L: doc_save_requested as the person (digest, no text)
  T->>G: commit on the KBL branch, open or update the PR, as the person
  T->>L: doc_saved (PR url, head) or doc_save_failed
  T-->>D: back to the dashboard with the save's number or a code; text and token dropped
```

- **As the person.** The save uses the source's GitHub App in its user flow, as the person-proof design already does
  ([Sources](sources.md#github)). The commit and pull request are theirs, and GitHub limits the token to what both the
  App and the person may do, so a person who cannot push to the repo cannot save to it. KBL adds no right the person
  lacks. A repo with no grant (no App, or no write permission for the person) shows Save disabled with the reason.
- **One branch per doc.** The branch is `kbl/<feature>/<doc-slug>`. The first save opens a pull request from it
  against the default branch (`mode: new_pr`). Later saves add a commit to the open one (`update_pr`). A save with no
  open pull request and an existing branch that has moved is a conflict, and the dashboard merges again. Once the
  log holds the doc's pull request merged or closed, `update_pr` is refused (`pull_request_closed`), and the next
  `new_pr` uses `kbl/<feature>/<doc-slug>-<base>`, the first seven characters of its base, since the old branch may
  still be there. An update reads the pull request from GitHub first and commits to its own head branch, and a pull
  request GitHub already shows merged or closed is a `conflict`, so a save that ran ahead of ingest still opens a
  new one next time.
- **The text waits in memory.** The text is at most 256 KiB UTF-8, the same bound as a spec copy. The tracker keeps
  it in its own memory while the person is at GitHub, for at most ten minutes, and writes the record with its
  `digest`. It is never in the cache, the content-addressed store or the log, and it goes when the save ends.
- **The user token.** The tracker exchanges the authorization code with the App's client secret and the PKCE verifier,
  and makes the commit and the pull request itself, as the person, with their user token. The token is never stored,
  not even sealed: it lives in the tracker's memory for that one request and is dropped when it ends. A tracker that
  restarts mid-save loses it, and the save fails as `expired`.
- **What the tracker writes.** A commit to the branch with the saved bytes, a pull request title `Update <path>` and a
  body that names the feature and the person and says it was edited in KBL. The body holds no doc text. The tracker
  commits only on the base the request named, and moves the branch with an unforced update. A `422` or a moved head is
  `doc_save_failed` with `conflict`.
- **Limits.** One save per doc per person per 10 seconds, 30 an hour per person, and 5 open KBL branches per person per
  feature.
- **Merging is not done by KBL.** A person reviews and merges the pull request in the source like any other change.
  Once merged, ingest reads the doc at the new default-branch commit and the derived links follow.
- **A file that is not there yet.** A linked file ingest looked for and did not find has a failed read with code
  `not_found` and the default-branch commit it looked at, which the docs page shows as `error.commit`. The editor
  bases a `new_pr` save on that commit, and the commit adds the file, so a spec can be written in KBL before it exists
  in the repo. Until ingest has looked there is still no base, and Save says so. Once the pull request merges, ingest
  reads the file at the new head like any other.

A new feature can start its spec the same way. The New feature dialog asks where the spec comes from: a new file from
the spec template (the default, at `docs/design/<title>.md` unless another path is typed), a file already in the repo,
or none yet. With a file, the dialog links it as the feature's spec and as a spec artifact after the feature is made,
and opens the Spec tab. A spec file that is not in the repo opens on the template, with the feature's title as its
heading and the usual sections, and the first save opens the pull request that adds it. The template states no
requirement, so it publishes as it stands; its Requirements section says in a comment how a requirement names its
proof ([Requirements and their proof](#requirements-and-their-proof)).

From the desktop and phone apps, `docs/save` takes `app: true` and answers a one-time start link and the text's
`digest` instead of the authorize URL. The app opens the link in the system browser, which gets the binding cookie and
goes on to GitHub; the callback then also checks that the GitHub account is the person's, and ends on a page. The app
follows `doc_save_requested` with that digest on `work.events` ([native-sign-in.md](native-sign-in.md#saving)).

The App's Contents permission has to rise from read to write for this, and so does Pull requests. That also raises the
reach of the installation token ingest uses, so ingest asks for installation tokens with `permissions` narrowed to
what it uses (Contents read), as GitHub lets it do per token. Only the person's user token, held by the tracker for one
save, carries Contents write.

## Modeler views

All of these come from the fold and the doc summaries. They write nothing and suggest no text.

- **Rulings in the spec.** A spec section can name the rulings it covers with a marker comment right under its
  heading, `<!-- kbl: D3 D5 -->`. It stays in the repo, is invisible when rendered and is reviewed in the pull
  request. Each section's margin lists the rulings its marker names, and the rulings no section names are flagged. At
  publish the `covers` list is prefilled from the markers, and the person confirms it, so the fold's coverage rule
  does not change. A "Cover this ruling" button inserts the marker line as a text edit in the buffer. It adds a
  reference, not words.
- **Diff between spec commits.** A line diff of two spec copies (the ones ingest already stores by digest), with the
  rulings each change brings in or drops from the markers and from `covers`.
- **Split preview.** The tracker's publish logic, run as a function of the fold in wasm on a copy: the `split` item
  publishing would open, its depth, and its cost against the feature's budget, with `split_refused` or `over_budget`
  shown as the fold would. It is the same code as the fold, so the preview cannot promise what publish refuses.
- **Supersede chains.** For each ruling, what it replaced and what replaced it, from the existing fold.
- **Proposals in the margin.** Open proposals sit at the section they name. A person's and an agent's
  `ruling_proposed` may carry `section` (a heading slug), and one without a section lists under "Not placed". Accept
  and reject appear for deciders, with the feature page's own button states.

## Requirements and their proof

A spec is ready to publish when every requirement in it says how it will be shown to hold. From format 43 the fold
checks this at publish, so the split agent never starts from a spec whose requirements nothing will prove.

- **A requirement** is a line with an RFC 2119 keyword in capitals as a word of its own: `MUST`, `SHALL` or
  `REQUIRED`. Code spans, fenced code and HTML comments do not count, and neither does the lower case word. This is
  deliberately mechanical: a requirement cannot slip past the gate because nobody tagged it.
- **A proof** is named in a section's `kbl` marker, beside its rulings: `check:dev/check-export.mjs` for a check,
  `scenario:"Old orders go"` for one of the feature's [holdout scenarios](../work-tracker.md#holdout-scenarios), or,
  from format 52, `property:rows_round_trip` for a property-based test, which states the requirement over generated
  inputs instead of a handful of cases. A
  name with spaces goes in double quotes, and a quoted name is one word, so a `D5` inside it names no ruling. A
  section's proof covers its subsections, and text above the first heading is the part named `top`.
- **What ingest records.** The `doc_read` summary of a Markdown doc lists the proofs and the sections that state a
  requirement and name none (`unproven`), from the same walk that finds the markers. The tracker drops both on a log
  below 43, and after the raise reports each doc as unread once, so ingest reads it again and the fold marks that
  read `gated`.
- **The gate.** From format 43 `spec_published` is refused with `spec_unread` unless ingest's gated read is of that
  very commit of the file the spec link names, with `unproven` while the read lists any section, and with
  `unknown_proof` when a proof names a scenario the feature does not have. A check's name is not checked: the fold
  never runs code, and the name is a pointer for the person and the verifying agent. Publishing a commit older than
  the newest read is refused too, since the fold keeps one read per file; the publish dialog starts on that commit.
- **In the editor.** The margin of the spec file says whether the text is ready, marks each section that states a
  requirement with no proof, and lists the proofs a section names. The publish dialog says the same of the commit
  ingest read, and its preview shows the refusal publish would give, since it runs the fold's own step.

## Requirement shape

A requirement that names its proof can still be vague about when it applies. A spec can ask for its requirements in
the EARS shapes (Easy Approach to Requirements Syntax, Mavin et al., 2009), which make the trigger and the condition of
each one explicit, and from format 52 the gate holds such a spec to them.

- **Asking for it.** A `kbl` marker anywhere in the doc names `ears`: `<!-- kbl: ears -->`. A doc that does not ask is
  not held to the shapes, so no spec stops publishing on the raise.
- **The shapes.** A requirement sentence is `the <system> SHALL <response>`, or `MUST`, either with `NOT`, with up to
  three clauses before it: `When <trigger>,` for an event, `While <state>,` for a state, `If <trigger>, then` for an
  unwanted event (`then` may be left out) and `Where <feature>,` for an optional feature. The system's name is 1 to 12
  words, and a clause's condition runs to the first comma that the main clause or another clause follows, so a list
  in it may hold commas. `REQUIRED` alone, `Each claim MUST name its attempt` and a sentence whose subject does not
  start with `the` are in no shape. It is checked by paragraph, so a sentence may run over lines; a list item and a
  table cell are each their own paragraph, and code spans count as one word.
- **What ingest records.** The `doc_read` summary lists the sections with a requirement in no shape (`unshaped`), only
  for a doc that asks. The tracker drops the list on a log below 52, and keeps a property proof there as a check, which
  it also is.
- **The gate.** From format 52 `spec_published` is refused with `unshaped` while the read lists any section. The
  shape is a matter of form, so this never lets through what the proof gate would refuse.
- **In the editor.** For a doc that asks, the margin says whether every requirement is in a shape and marks each
  section with one in none; the publish dialog says the same of the commit ingest read.

## Flowcharts

Flows are Mermaid files in the repo, with kind `flow`.

- **Authored two ways.** A person writes one in the editor, with Text mode and a live preview beside it. Or the analysis
  agent opens a pull request that adds or changes one, through the same path as any agent's pull request. Merging it is
  a person's act. After that, a person (or an accepted `doc` proposal) links the file.
- **Not drawn: a list form.** The planned rendering with the Mermaid library is not built, because it needs a new
  dependency (see [Rendering libraries](#rendering-libraries)). An in-tree reader lists a `flowchart` or `graph`'s
  nodes, edges and subgraphs and a `sequenceDiagram`'s participants, messages and notes, as text. Nothing in the file
  is run: `click` directives, `%%{init}` and HTML labels are named, and the view says "This diagram uses features KBL
  does not draw. Open on GitHub." Labels are text, always.
- **Binding steps to docs and items.** A comment line in the file, `%% kbl A -> docs/orders.openapi.yaml#GET /orders`,
  binds node `A` to a doc and an optional section. GitHub ignores it. The binding is in the repo, reviewed with the
  diagram, and read into `doc_read`'s `nodes`. A step with a binding shows the items that link that doc with role
  `changes`.
- **Live overlay.** Each bound step takes the status of its items (no items, not started, in progress, blocked,
  done, as recorded) as a word and a mark, never colour alone. The step links to its doc and to the items. It is a
  list, for every diagram type, since nothing is drawn.
- **Bounds.** A flow doc is at most 256 KiB, 200 nodes and 1,000 edges, and the reader stops there. The `%% kbl` lines
  are read by the in-tree summary function.

## Analysis agent

When a spec is first published, or when a person asks (`analysis_requested`), the fold opens one `analysis` item under
the feature. It draws on the feature's budget like a `split` item, hangs at depth 1 and is claimed by an eligible agent
like any other. Re-analysis after a spec change is a new item. It never edits an old one.

The agent reads through `work_docs`: the docs and their summaries, the feature's items and links, and the code index
digest. It writes through `work_propose_link` and the normal pull-request path:

1. **Triage proposals.** Which docs each item touches (`item_doc`), the order (`edge`), and docs that are missing or not
   yet linked (`doc`, `doc_rel`). They are proposals in one queue per feature, decided by a person.
2. **Flow diagrams.** A pull request that adds or changes `flow` files. After merge they become docs.
3. **Code links.** `item_code` proposals naming the symbols an item will change. A person confirms them, or they are
   confirmed when the call graph already contains the symbol and a deterministic rule agrees, which the fold checks
   (`code_analysis_read` listing the symbol as present in the index).

Bounds, in the same spirit as ruling proposals: at most 40 open proposals per agent per feature, 100 from all agents,
200 in all per agent, and 1000 kept on a feature. A claim that ends leaves its proposals open for a person to reject.
Nothing an agent writes holds work until a person accepts it or a deterministic source agrees. A wrong proposal costs
a rejection, never a silent block. The page shows each step of the analysis on the item's attempt, as for any agent.

## Call graph

CI produces a call graph per commit with a deterministic tool, and KBL reads it. Neither KBL nor an agent computes it.

- **The file.** A CI job runs rust-analyzer's SCIP output (or another SCIP indexer) and `kbl-tool code-index`, which
  turns the SCIP index into `kbl-callgraph/1`: nodes (symbol, file, line) and caller-to-callee edges. It is JSON, not
  compressed (the workspace has no deflate library), at most 16 MiB, and written to the branch `kbl-index` as
  `index/<commit>.json`, so ingest needs only Contents read.
- **What ingest accepts.** It reads the newest index for a default-branch commit, validates the schema, and refuses a
  file over the size, 500,000 nodes, 2,000,000 edges, a symbol over 256 bytes, a duplicate node or an edge to a node
  that does not exist. It stores the validated file in the team cache under its digest and writes `code_index_read`
  with counts only. The index shows its age in commits, and an old one is flagged, not trusted less.
- **Slices, not the whole program.** From the symbols an item links (`item_code_linked`), ingest takes the
  neighbourhood out to two calls, at most 300 nodes and 1000 edges for a feature. It stores that slice by digest. The
  view draws the slice. A feature that links too many symbols is told to narrow them, and the slice is cut by a fixed
  order.
- **What the fold derives.** `code_analysis_read` carries pairs: an item-to-item edge where A's symbols are called by
  B's (reason: the call path, kept in the slice), and an overlap where two ready items link the same symbol. The fold
  treats the edges as derived edges under the same rules as docs (explained, dismissable, skipped if they would make a
  cycle, counted against the 20 per item). Overlaps are warnings on both cards and on the graph, and block nothing, so
  a person can order them with a hard edge or leave them. The record is recomputed whenever the index or the links
  change, and `links_version` ties it to the links it read, so the fold ignores one that is stale.
- **Verifiable.** The edge function is a pure function in `kbl-core`, and `kbl-tool code-edges` runs it on a file and a
  link list, so anyone can check what ingest wrote.
- **Symbol search.** Linking a symbol needs a picker. The tracker serves
  `POST .../code/symbols {repo, query}` from the stored index with a prefix search, at most 50 results.

## The light

`feature_light` gets two changes. Both read records and counts, never text, as before.

- Condition 8's exclusion list gains `analysis`: at least one item other than `split`, `spec_update`, `rework` and
  `analysis` must exist.
- A new red condition 9: no derived edge is skipped for a cycle or omitted over the cap, and no `doc_read` of a linked
  doc has a stale `error` that is newer than its last good read. The page lists the doc and the error code. An open
  `analysis` item is amber like other open work, and open proposals about edges and docs do not hold the light, because
  they order work and bind nothing.

## What it maps to in Felix

Nothing new. The records go on `work.events`, and the tracker stays the only writer.

| Part | Felix |
|---|---|
| The records above | `work.events`. The fold keeps docs, rels, derived edges, proposals and links in the tracker's memory and rebuilds them on start |
| Doc text, saves | Never on the log or in the cache. A save's text waits in the tracker's memory for at most ten minutes |
| Spec copies, call-graph files and slices | The team cache by content hash, like feature spaces' spec copy. Written once, never changed |
| The page's read model | A cache key `docs/<feature>`, a projection written with `cache_put_if`, rebuilt from the fold |
| Analysis items | The same ready streams and one consumer group as every item |

## Failure cases

- **A doc read fails.** The last good summary stays in force and the page shows the error code. The light goes red only if
  the error is newer than the last good read.
- **A file is renamed or deleted upstream.** Ingest records `doc_read` with `error: not_found`. Derived rels drop out of
  the fold since the summary is gone, and the page says so. A person unlinks or relinks the doc.
- **Two people edit one doc.** Each has their own draft. The second save sees a moved head and merges against it, or
  takes the conflict view.
- **A save is lost.** The tracker wrote `doc_save_requested` and then stopped. The text and the token were only in its
  memory, so the save cannot complete: the next read of the feature, or the next save of the doc, writes
  `doc_save_failed` with `expired`. The person saves again. The draft is still in the tab.
- **A pull request is closed unmerged.** Ingest reads it closed, the editor says **PR closed**, and the next save
  opens a new pull request on the commit ingest last read, from a new branch. The old branch stays.
- **A cycle through derived edges.** The edge is skipped and shown, the light turns red, and a person dismisses or fixes
  the link. Work is never wedged, because a skipped edge holds nothing.
- **A derived edge holds an item whose blocker was dropped.** The blocker closed as dropped by a person counts as done,
  like any `depends_on`.
- **The feature closes.** Links, saves and proposals are refused with `feature_closed`. Reading still works.
- **An index is missing or old.** The call-graph tab says so. Nothing derived from code appears, and nothing is held
  back by it.
- **A format that is not raised.** The new routes are refused with `format`, and everything else works.

## Threats

Every new route, tool and record kind gets a row in [threat-model.md](../threat-model.md) with the build, and CI fails
without one. The analysis is here first.

| Route or record | What an attacker controls | What they could steer | Check |
|---|---|---|---|
| `POST .../docs/save` | `text`, `base`, `doc`, branch name inputs | Write to a repo the person cannot reach, overwrite someone's work, push text that looks like it came from a reviewer | The token is the person's own, so GitHub enforces their access. The branch is derived from ids, not typed. The tracker commits only on the named base and moves a branch only unforced. The tracker refuses a person below triager, and checks the role again when GitHub sends the browser back. Rate limits and the 256 KiB bound apply. The commit and PR name the person |
| The user token in the save | A forged callback, a replayed code or state, a tracker's memory | Use a person's GitHub write access, or make a victim's token commit an attacker's text | The callback needs the state of a save waiting in memory and the binding cookie of the browser that started it, and takes the save once. The code is exchanged with the client secret and the PKCE verifier. The token is never stored, sealed or logged: it lives in the tracker's memory for the one request. Anyone who can read the tracker's memory can use a token for that request, which the threat model states |
| The App's raised Contents and Pull requests permission | A leaked ingest installation token | Push to any repo of the installation | Ingest asks for installation tokens narrowed to the permissions it uses, Contents read among them. Contents write exists only in a person's user token |
| `doc_linked` and its `path` | Repo, path, kind | Read or write a file outside the intended repo, path traversal, a symlink to a secret | Plain segments only. The repo must be one the team's source rules name. Ingest refuses a symlink or a non-regular file as `not_text` |
| `doc_read` | Nothing directly: it comes from file content | Plant a summary that lies about a file | Ingest alone writes it, from the file at a default-branch commit, with the commit and digest. A person can recompute it with the same function. A doc read from a pull-request head is never accepted |
| Derived edges | Anyone who can merge to the default branch | Hold work back by writing refs into a model or an API file | Needs merge rights on the default branch. Capped at 20 per item, explained on the page, dismissable by a person, never applied when they would make a cycle. The light turns red when one is skipped, so a poisoned file shows |
| `dependency_dismissed`, `edge_added`, `edge_removed` | Item ids, `why` | Remove a real blocker, or add a false one | Triager or above. Items must be under the feature. A cycle is refused. The record names who, and the page shows it |
| `analysis_proposed` | `what`, fields, `reason`, `docs` | Plant a text or a link in front of a person, fill the queue, steer order | Binds nothing until a person accepts. The writer must hold an `analysis` item under the feature. Per-agent and per-feature caps. Fields are validated as the real records would be. The reason is plain text, at most 200 bytes, redacted for secrets |
| `analysis_accepted` | `q` | Accept an old proposal that no longer holds | The fold re-checks every rule at accept (cycle, caps, items still under the feature) and refuses with the reason, writing nothing |
| Markdown rendering | Any text in a doc | Script, a `javascript:` link, a tracking image, raw HTML, a link that looks like a button | Nodes, not HTML. Raw HTML is shown as text. Links allow `http`, `https`, `mailto` and repo-relative paths, open with `rel="noopener noreferrer"`, and show the host. Images are not fetched (CSP `img-src 'self' data:`), and the alt text and link show. Front matter is ignored. Node count is capped at 20,000 |
| OpenAPI and JSON Schema parsing | Any file content | A parse bomb: deep nesting, a huge file, alias expansion, a `$ref` loop or a `$ref` to a URL | 256 KiB, depth 64, 50,000 nodes, YAML aliases never expanded, `$ref` only in-document or repo-relative among linked docs, 8 hops, never a network fetch. The parser runs in wasm in the page and in ingest |
| Mermaid files | Any file content | `click` handlers, HTML in labels, `%%{init}` to set styles or scripts, an enormous diagram, a binding to a path outside the repo | Nothing is drawn or run: an in-tree reader lists the diagram as text, names `click`, `%%{init}` and HTML labels as not drawn, and stops at 256 KiB, 200 nodes and 1,000 edges. A binding names a plain repo path (no `..`, `.` or leading `/`) or binds nothing. If the Mermaid library is added later, it runs with `securityLevel: 'strict'` and its SVG is checked for `script`, `foreignObject`, `style` and `on*` before it is shown |
| The editor's clipboard and drafts | A pasted file | Hidden characters (bidi controls) that change what a reviewer sees | The editor shows bidi and zero-width characters visibly. Drafts stay in `sessionStorage` of the tab, per person and doc |
| `code_index_read`, the call-graph file | CI output, so anyone who can push to `kbl-index` or change the CI job | Forge links that order work, hide an overlap, or crash the page with a huge file | Same trust as the repo's code. Size, node, edge and symbol limits, schema validation, duplicates and dangling edges refused. The page reads a slice of at most 300 nodes, not the file. Derived code edges obey the doc edge rules, so a forged file costs a dismissal |
| `code_analysis_read` | Ingest, if compromised | Order work | Ingest alone writes it. The edges are pairs of items under the feature, at most 100, with a reason in the slice. They are dismissable. The pure function lets anyone recompute |
| `item_code_linked` | Symbols | Fill the index search, or link a symbol that does not exist | At most 50 per item. A symbol not in the index is allowed but flagged "not in index" and gives no derived edge |
| `POST .../code/symbols` | `query` | Read the whole index through search | Prefix search, at most 50 results, viewer and above, rate limited |
| Metrics | None | Rank people | They count docs, edges, proposals and saves and the time a proposal waited (a histogram for p50 and p85), per team only, never per feature, doc or person |

Abuses these rows do not fully stop, and the plan accepts:

- A person with merge rights can write a bad ref. The check is who may merge, not whether the file is right. The fold's
  reasons and the dismissal make it visible and reversible.
- A triager can add a wrong hard edge. It is shown with its author, and removable.
- The tracker briefly holds a user token in memory while exchanging the code. If GitHub's PKCE flow works for the App,
  the browser can exchange it and the tracker never sees it (see [Open questions](#open-questions)).
- Validation of OpenAPI and JSON Schema covers the fields the forms edit, so a file can pass KBL and fail a stricter
  tool. The pull request's own CI is where that is caught.

Gaps to file with the build are those of the other person routes: no per-person quota beyond the rates above, and tokens
are long-lived ([#121](https://github.com/GetFelix/KBL/issues/121)).

## Metrics

Per team: linked docs by kind, derived edges applied, skipped, omitted and dismissed (a high dismissal rate says the
derivation is noisy), link proposals by kind and state, the time a link proposal waited for the person who accepted
or rejected it (a histogram to read p50 and p85 from, never a mean), and saves by outcome (`saved` or the code of
`doc_save_failed`). Feature writes on the docs count under the feature acts. Nothing is per feature, per person or
per agent, and no number ranks either. The series are in [metrics.md](../metrics.md#tracker).

## Out of scope

- Storing doc text in KBL, or a KBL-only doc with no repo.
- A model writing, rewriting or suggesting doc, ruling or spec text. The marker line and a form change are references
  and edits the person makes.
- Merging a pull request, or publishing a spec commit, automatically.
- Full OpenAPI or JSON Schema validation, code generation from docs, or a mock server.
- Diagram editing by drag and drop, and a live overlay on diagram types other than flowcharts.
- Call graphs for languages with no SCIP indexer, and a whole-program call graph view.
- Real-time co-editing of one buffer. Two people edit two drafts and merge.
- Estimates, velocity and anything that ranks people or agents.

## Open questions

1. **User token without the tracker seeing it.** The tracker exchanges the App's authorization code, so it sees the user
   token for a moment. If GitHub's PKCE support for the App's user flow allows a browser-side exchange, the browser can
   seal the token itself. *Recommendation:* build with the tracker exchange and the threat-model line above, and switch
   to PKCE in the browser if the App supports it when step 5 starts.
   Decided: take the recommendation. Then decided at step 5: the tracker exchanges the code (with PKCE) and commits
   itself, as the person, and never stores the token, so there is nothing to seal and no worker sees it.
2. **One App or two.** (Decided: one App, as recommended. The option of a second App stays documented.) Raising Contents to write on the same App changes what a leaked App key could do, even though
   ingest narrows its installation tokens. *Recommendation:* one App for 0.5.0, with a documented option for an org to
   register a second, separate "KBL editor" App that only the user flow uses, named per source.
3. **Lossless YAML edits.** Minimal text edits cover most OpenAPI files, but anchors, merge keys and flow style fall
   back to Text mode. *Recommendation:* accept that, show the reason, and count in metrics how often it happens.
   Decide on a full lossless library only if the number is high.
   Decided: take the recommendation. Then at step 12: the fallback is shown with its reason, but not counted. The form
   runs in the page and writes nothing, so the tracker never sees it, and counting it would mean a new route for page
   telemetry. Ask people instead, or add the count with that route if the question comes back.
4. **Where CI puts the call graph.** Options: an orphan branch (`kbl-index`, needs only Contents read for ingest),
   a release asset, or an Actions artifact (needs the `actions` permission). *Recommendation:* the orphan branch, with
   a pruning rule of the newest 20 commits.
   Decided: take the recommendation.
5. **Drafts across tabs and devices.** `sessionStorage` loses a draft when the tab closes. *Recommendation:* keep it for
   0.5.0 and offer "Save as pull request" as the durable step. A server-side draft would put doc text in KBL's cache for
   long, which this design avoids.
   Decided: take the recommendation. Revised by KBL builds KBL step 13: the draft moves to `localStorage`, so it
   survives closing the tab on this device. It still never leaves the browser, and signing out clears it.
6. **Where comments on a doc live.** Review comments belong on the pull request. *Recommendation:* the editor links to
   the pull request and shows its state, and builds no comment system.
   Decided: take the recommendation.
7. **Component docs.** A `component` is Markdown with no derived content, so its rels are all by hand. *Recommendation:*
   keep it that way. A front-matter convention can come later if people ask.
   Decided: take the recommendation.
8. **Format number.** (Decided: 31.) 31 assumes v0.4.0 raises none. *Recommendation:* take the next free number when step 3 starts,
   and put it in the upgrades table in the same change.
9. **Size of `code_analysis_read`.** `code_analysis_read` holds up to 100 edges and 100 overlaps in one record.
   *Recommendation:* step 11 checks the worst case against the log's record limit and lowers the caps if it does not
   fit.
   Decided: take the recommendation. Checked in step 11: the record carries item pairs only, and its reasons are in the
   slice, so the worst case (100 edges and 100 overlaps of 64-byte item ids, a 256-byte repo) is about 29 KiB as
   logged, under felix-gateway's 64 KiB payload. The caps stay at 100. A test pins it.

## Implementation issues

Filed in build order as [#581](https://github.com/GetFelix/KBL/issues/581) to [#592](https://github.com/GetFelix/KBL/issues/592), steps 1 to 12. Each updates [threat-model.md](../threat-model.md) and the
docs it touches, ships by itself, and says what it proves. S is under 300 changed lines, M up to 800, L more. All
assume feature spaces (v0.4.0) is released. Step 1 needs no new format.

1. **Dependency graph on today's edges.** Layered layout, critical path, blocker chains and ready-set ordering in
   `kbl-core` and wasm. The graph view and its list form, filters in the address, live updates, collapse, and the
   layout budget in `check/budget.mjs`. Depends on: none. L. Proves: #563 on hard `depends_on` alone, the layout meets
   its time bound at 200 items, and the list and graph read one structure.
2. **Doc records, rels, links and derived edges.** The doc, rel, item-link, edge, dismissal and analysis-request
   records, the fold with the order, skip and caps above, the new format, the `section` field on `ruling_proposed`,
   golden logs, the light's condition 9, and the graph's edge kinds. Depends on: 1. L. Proves: replay gives the same
   derived edges, a cycle skips and goes red, an old log is unchanged, and a refused record writes nothing.
3. **Reading docs.** The summary function for `api`, `model` and Markdown docs (parse limits, spans, the YAML choice),
   `doc_read` through ingest, the tracker's routes for docs, rels, links and edges with person and agent checks, the
   `docs/get` read, and the threat rows. Depends on: 2. L. Proves: the same summary in ingest and in wasm, parse bombs
   and bad paths are refused, and a pull-request head is never read.
4. **Artifacts tab and the editor.** The lockfile PR for CodeMirror, the CSP spike, the editor in Text and Preview
   modes with the Markdown renderer, problems, keys and palette entries, drafts and the leave guard, the open-at-commit
   rules, read-only with a reason, and the accessibility checks in the browser check. Depends on: 3. L. Proves: the
   editor runs under the real CSP with no violation, one undo history, Esc is not a trap, and untrusted Markdown
   renders as text and safe links only.
5. **Save as a pull request.** The App's user flow, `docs/save` with the text in the tracker's memory, the tracker's
   commit and pull request as the person with a token it never stores, `doc_saved` and `doc_save_failed`, the
   three-way merge and the conflict view, rate limits, and the permission change with the narrowed installation tokens. Depends on: 4. L.
   Proves: the save is the person's, a moved head becomes a conflict view and never an overwrite, no text is on the
   log, and a lost request fails as `expired` and not as a stuck save.
6. **Model forms.** The JSON Schema validator and the span-preserving edits, the model form, the preview and its
   reference graph, `$ref` pickers over linked docs, and the one undo history across form and text. Depends on: 4. M.
   Proves: a form change touches only its span, and comments and key order survive, and a node the form cannot patch is
   read only with a reason.
7. **OpenAPI forms.** The operation, parameter, body and response forms, the endpoint preview, the derived `accepts`
   and `returns` shown live in the editor before save, and the unlinked-reference prompt. Depends on: 6, 3. L. Proves:
   a preview of an unsaved edit shows the same derived rels the fold makes after merge.
8. **Modeler views.** The `kbl` markers and their margin, coverage and the flagged rulings, the spec commit diff, the
   split preview as a fold function, supersede chains and proposals in the margin with `section`. Depends on: 4. M.
   Proves: the preview refuses what publish refuses, and coverage from markers matches the fold's `covers`.
9. **Analysis item and proposals.** The `analysis` kind and its opening on publish and on request, `work_docs` and
   `work_propose_link`, proposal caps, accept and reject with re-checks, confirmed edges as hard edges, and the
   proposals queue in the dashboard. Depends on: 3. M. Proves: a proposal binds nothing until accepted, a cycle is
   refused at accept as well as at proposal, and caps stop one agent from taking the queue.
10. **Flowcharts.** Opens with a spike: bundle size, lazy load on flow views only, and a hostile corpus under the real
    CSP with strict security. Then the Mermaid library in a lazy chunk, the SVG check, the `%% kbl` bindings in
    `doc_read`, the preview in the editor, the live overlay and its list form, and the fallback (SVG rendered in CI)
    if the spike finds a blocker. Depends on: 4, 1. L. Proves: no CSP violation, a hostile diagram is text, and overlay status equals the
    items' recorded status.
11. **Code index and call graph.** `kbl-tool code-index` (SCIP to `kbl-callgraph/1`) and the CI example, ingest's
    validated read, `code_index_read`, item code links and the symbol search, the slice, `code_analysis_read`, derived
    code edges, overlap warnings, and the call-graph tab. Depends on: 2, 9. L. Proves: a forged or oversized file is
    refused, derived code edges follow the doc edge rules, and `kbl-tool code-edges` reproduces ingest's record.
12. **Close-out.** Metrics, the tracker's reload test with docs, `dev/check-spec-editor.mjs` (a save conflict, a parse
    bomb, a hostile Markdown and Mermaid file, a forged call graph, a cycle through derived edges, against the dev
    stack), the upgrades table row, `work-tracker.md`, the dashboard UX page and the docs-site status rows. Depends
    on: 1 to 11. M. Proves: the milestone's claims hold end to end and every doc claim has code behind it.

### What step 4 built

Where step 4 differs from the text above, the code is the source:

- The text editor is a native `textarea`, not CodeMirror. npmjs is not reachable from the build machines, and the
  design's own bar (no new dependency without the lockfile PR) cannot be met in this step. A textarea gives one undo
  history, input methods and a text selection for free, and passes the same CSP with no spike needed. A rich editor
  can replace it behind the same buffer later.
- Markdown preview is a bounded parser in `app/src/logic/markdown.rs` that returns a typed node list, with the
  rules of the Markdown row in [Threats](#threats). It is not `pulldown-cmark` in wasm, because the step adds no
  Rust dependency to the wasm build. It keeps the property that matters: no HTML string exists.
- No route returns a doc's text, so the editor cannot open the repo's version. The buffer starts from a draft kept in
  the tab or a file the person picks, and the header names the commit it is based on. Reading the text at that commit
  belongs with step 5, which has the person's repo grant.
- Text and Preview only. Form mode and the three-way merge come with steps 5 to 7. Save is shown, disabled, with its
  reason. Mod+F is the browser's own find. Tab moves focus unless the person ticks "Tab indents" (the narrower of the
  two readings of the design).
- Read only for anyone who is not a triager or above, and for a closed feature, with the reason shown.


### What step 5 built

Where step 5 differs from the text above, the code is the source:

- The tracker, not ingest, exchanges the code and makes the commit and the pull request, as the person, with their user
  token. The token is never stored, not even sealed to the worker group, and no cache entry holds the text: both live
  in the tracker's memory for the one save. The save route answers GitHub's authorize URL and writes nothing;
  `doc_save_requested` is written when GitHub sends the browser back, so a save the person cancels at GitHub leaves no
  record. A save lost to a restart is ended as `expired` by the next read of the feature or the next save of the doc.
- Saving is off unless the tracker is started with a save file (`KBL_SAVE_FILE`: the App's client id, its client
  secret file, the tracker's public URL and the dashboard's). The page says so on a disabled Save.
- The callback is `GET /v1/docs/save/callback`, one route for every team. A binding cookie (HttpOnly, `SameSite=Lax`,
  scoped to that path) ties it to the browser that started the save, so another site cannot finish a save with a
  victim's GitHub session. The person's role is checked again there.
- The branch is `kbl/<feature>/<doc number>-<path slug>`, so two docs whose paths slug alike do not share one. The
  commit is made with the Git Data API on the base commit, and the branch is created at it, or moved to it unforced.
- Whether the person can push to the repo is known only at GitHub, so Save is not disabled for it in advance: a repo
  they cannot write ends as `no_grant` and the page says why.
- Only a triager or above saves, not the owner or a decider below triager. Linking is a decider's; editing a file's
  text is triage, as wiring is.
- `update_pr` adds a commit only to the person's own pull request, at the head the log holds for it. Someone else's
  pull request, or one whose last save failed with `conflict`, gets a new pull request on the commit ingest read. A
  merged pull request whose branch was deleted costs one `conflict` and the next save opens a new one.
- No three-way merge and no conflict view. A moved head is `doc_save_failed` with `conflict`, the draft stays in the
  tab, and the page says to reload and save again. The merge comes with a later step.
- The editor still cannot open the repo's text: there is no read of a file's text, so the person starts from a draft or
  a file they pick, as in step 4. An empty text is refused in the page, because it would empty the file.
- No cap of 5 open branches per person per feature: one branch per doc, one save of a doc at a time (the fold refuses a
  second pending save), at most 4 saves waiting at GitHub per person and 256 in all.
- Ingest's installation tokens are narrowed to what ingest uses, not to read only, because ingest writes issues, pull
  requests and Actions re-runs: Contents, Checks, Commit statuses, Administration, Members and Metadata read; Issues,
  Pull requests and Actions write; each no higher than the installation grants. A grant GitHub will not report is not
  narrowed, and ingest says so in its log.

### What step 6 built

Where step 6 differs from the text above, the code is the source:

- The form, the checks and the edits are in `core/src/model_form.rs` and run in the page through wasm
  (`model_form`, `model_problems`, `model_edit`, `model_graph`), so the form and the text cannot disagree. Offsets
  cross into the page in UTF-16 units, as the text box counts them. No dependency is added: YAML is read with the
  `yaml-rust2` events `doc_read` already uses, placed by line and column, since its own index counts characters.
- A form change is typed into the text box (`execCommand('insertText')`), and the form's Undo and Redo run the text
  box's own history, so there is one history across form and text. The text box stays in the page, out of sight, while
  Form mode is shown. A browser without `insertText` on a text box still gets the change, outside the history.
- The `$ref` picker offers the file's own definitions and the feature's other linked model files. It cannot list the
  definitions of another file, because the page holds only a count of them from `doc_read`; a `#/$defs/Name` after a
  file name is typed in Text mode, and the check does not say whether that name exists.
- `oneOf`, `anyOf` and `allOf` are listed with their members and edited in Text mode, as are `items` that refer to a
  schema and a field that allows more than one type. Flow-style maps and lists are edited in place.
- The mode key now goes text, form, preview for a model and text, preview for Markdown kinds. A model's preview is
  the field tables and the reference graph, drawn with the dependency graph's layout and listed in words under it.

### What step 7 built

Where step 7 differs from the text above, the code is the source:

- The form, the checks and the edits are in `core/src/api_form.rs` and run in the page through wasm (`api_form`,
  `api_problems`, `api_edit`, `api_preview`), on the model form's parser, edits and JSON Schema check, with the same
  UTF-16 offsets and the same one history. No dependency is added.
- The derived `accepts` and `returns` are shown in Preview mode, under "Relations once this is merged", not in Text
  mode. The preview reads the unsaved text with `summarize`, as ingest does, and derives with `summary_rels`, which
  the fold's `derived_rels` and `unlinked_refs` now call too, so the two cannot drift. A test edits a file through
  the form's edits and checks that the preview's rels and unlinked files equal the fold's once that text is read.
- A schema is picked from a type written in place, a schema under `components/schemas` of the same file, or a linked
  model file of the same repo, written relative to the API file. A new type keeps the rest of an inline schema; a
  swap between a type and a `$ref` keeps its description and is refused, with the reason, for a schema with keywords
  of its own (properties, `oneOf`, and the like), which is changed in Text mode or moved to a model file. The fields
  of an inline object schema are listed, not edited.
- `components`, `servers`, `security`, `webhooks` and other top-level keys are not edited. Servers, security and
  webhooks are listed (20 lines each at most); the rest are named as kept. A parameter, body or response that is a
  `$ref` shows where it is defined and can be removed, and is changed there or in Text mode; a path item that is a
  `$ref` is read only.
- A new operation starts with a `200` response, since an operation needs one. A new path parameter is required. A new
  parameter, body or response is written with its keys in alphabetical order (`in`, `name`, `required`, `schema`),
  because the core's JSON values keep no insertion order. Removing a path's last operation removes the path.
- The check covers the version, paths and their templates against the declared path parameters, operation ids,
  parameters, bodies, responses, media types and the schemas under them. It does not walk `components`, so the
  preview's list of unlinked files can name a file the problems list does not.
- Link it is in the preview and beside an unlinked-file problem, for models as well as APIs. It sends the artifact
  page's link request for the open doc's repo, with the file name as title and the kind guessed from the path (an API
  path is `api`, anything else `model`), and is offered or shown disabled with its reason by the same check as the
  artifact page's link form. A linked model in the endpoint table opens in the editor, behind the leave guard.
- The mode key now goes text, form, preview for an API too.

### What step 8 built

Where step 8 differs from the text above, the code is the source:

- Markers, coverage and the diff are in `core/src/spec_marks.rs` and run in the page through wasm (`spec_outline`,
  `spec_cover`, `spec_diff`). `doc_read`'s Markdown summary is built from the same `outline`, so the margin's coverage
  and the summary's `covers` cannot disagree, and a test checks the two on the same texts. Offsets cross in UTF-16
  units, as in steps 6 and 7.
- The margin is a pane beside the text box, not a gutter on its lines: each section is listed with a button that moves
  the caret to its heading, the decisions its marker names (with what each replaced and what replaced it, from the
  fold), and, for the file the feature's spec link names, the open proposals placed at it. It shows for every Markdown
  kind, since any linked text can name decisions; proposals and "Not placed" show only in the spec file's margin.
  Cover this ruling becomes a Cover button beside each flagged decision with a choice of section, defaulting to the
  section the caret is in. It types one edit into the text box's history, so Undo takes it out.
- Accept and Reject in the margin open the feature page's own decision panel and reject form, with their button
  states, rather than deciding in place.
- The diff needs the stored copies, which the page could not read, so the tracker gains one read-only route,
  `POST /v1/work/features/spec/copy` `{feature, commit}`, for any person of the team. It answers only the copy the log
  names for a commit the feature published, checked against its digest, and stores nothing; the line diff runs in the
  page. It compares two published commits with a stored copy, chosen in the overview's Spec section, and says what the
  markers and the published `covers` bring in or drop. Above 1,000 changed lines, or for a text over 256 KiB, it says
  the change is too large to show line by line.
- The split preview is `preview_publish`, which applies the publish to a copy of the fold and asks
  `State::publish_split`, which the tracker's publish now answers with too. It shows in the publish dialog as it is
  typed, with the split's title, depth and the budget before and after, or the refusal. The dialog gains "Split the
  work again" to send `resplit`. The split id it names is the one the next offset would derive, so a record that lands
  first can change it. It cannot see the caller's role, which the publish checks.
- `covers` is prefilled from the markers only when the typed commit is the one ingest last read of the spec file, which
  the feature page now carries as `spec_read`; a "Use" button fills that commit. For any other commit the dialog
  says ingest has not read it and does not change the ticks.
- `section` is taken by the person route, the agent route and the agent tool `work_propose_ruling`, and needs format
  31. The page's propose form does not ask for one yet, and the person MCP tool `feature_propose_ruling` still refuses
  it, so a person's proposal from the page lists under "Not placed".

### What step 9 built

Where step 9 differs from the text above, the code is the source:

- `analysis_proposed` carries the proposal as one nested `link` object, tagged by `what` (`edge`, `item_doc`, `doc`,
  `doc_rel`, `item_code`), beside `q`, `reason` and `docs`. The feature is `item`, as on every feature record, and
  `analysis_accepted` and `analysis_rejected` name it and `q`. The proposer is a `source` of the agent kind: the agent,
  the `analysis` item it holds and the attempt, which the tracker reads from the claim and the fold checks against the
  hold, as for an agent's ruling proposal. Only the holder of an `analysis` item under the feature may propose
  (`not_holder`); another worker under the feature may not.
- A proposal is checked by the rules of the record its accept would write, when it is proposed and again when it is
  accepted: one core function, `State::link_accept_check`, does the second, so a proposal that was fine when made but
  would now close a loop, repeat a link or pass a cap is refused and writes nothing. A loop is `cycle` in both places,
  through hard edges only, as for a person's edge. `State::link_queue` lists the proposals with, for each open one, the
  reason an accept would be refused now; the tracker's `docs/get` and the page's fold both answer with it, so the
  Artifacts tab shows Accept off with the fold's own reason. The page's fold caches a feature's page, so a reason that
  turns on another feature (a loop through hard edges across trees) can lag there; the route decides again.
- A code link (`item_code`) can be proposed, with its item under the feature and its repo and symbol bounded, but an
  accept is `not_yet` until step 11 builds the code index and the item code records.
- An open edge proposal that an applied derived edge already makes is marked confirmed, when it is proposed and after
  every derivation. Confirmed is final and adds no hard edge: the derived edge holds the work, and if a person later
  removes the doc facts behind it, the edge goes as any derived edge does. The plan's "confirmed edges as hard edges" is
  not built.
- A duplicate is refused only against open proposals, so a rejected link can be proposed again; the lifetime share of
  200 per agent bounds that. The caps are per feature and count by the agent's key across its attempts.
- Accept and reject are a triager's or above, as wiring by hand is. The accept route refuses a body with a `reason`
  (`400`); a reject needs one of at most 1 KiB, redacted. A proposed doc must name a repo the team's work already
  names (`unknown_repo`), at the proposal and at the accept, as the link route requires. What an accept adds names the
  proposal (`proposal` on the doc, rel, item link or hand edge) and the accepting person as `by`; an edge's reason is
  the agent's.
- The first publish of a spec from format 31 opens the `analysis` item after the `split`, so the split has the budget
  first; an analysis the budget cannot pay flags the feature over budget, as a split does. `analysis_requested` opens
  one only when none is open, and otherwise only counts. The item is not work the light or the work summary counts.
  The publish preview names the analysis item it would open, and its budget after counts it. The `format_31` golden
  state changes for this: one new item, the feature's children gain it and its items left drop by one.
- The agent routes are `POST /v1/work/docs` `{item}` (a read, as a POST with a body like the other agent reads) and
  `POST /v1/work/docs/propose` `{item, link, reason, docs?}`, both refused with `not_analysis` for an item that is not
  an `analysis` item. The read answers `code_index: null` until step 11, and marks the caller's own proposals `mine`.
  The claim's `purpose` for an `analysis` item says what to read and propose and that nothing binds until a person
  accepts. The person MCP tool `feature_docs` is not built.
- Proposed edges are not drawn on the graph, dashed or otherwise: they are only in the queue, so the graph shows what
  holds work. The queue is a "Proposed links" section on the Artifacts tab, open ones first, with Accept, Reject (which
  asks for the reason in place) and, when no analysis item is open, a button to ask for one. The tab reads the tracker
  again when the page's own fold shows a new proposal or decision. The palette's "Show proposed links" opens the tab
  with the keyboard on the queue; it has no key of its own.

### What step 10 built

Where step 10 differs from the text above, the code is the source:

- The drawn diagram is not built. Drawing needs the Mermaid library, and adding it, or any other dependency, is still
  the repo owner's decision, so the spike, the lazy chunk, the SVG check and the CI-rendered fallback wait on that
  decision. What does not draw is built: the bindings, the reading of a diagram for the list form, the live overlay and
  its list form, and the editor's preview in list form. Every flow view says the drawing is not built yet.
- The `%% kbl A -> path#section` lines are read by one function, `kbl_core::flow::bindings`, into `doc_read`'s `nodes`
  (`{id, doc, section?}`), which ingest's summary and the editor's preview both run. A path is written from the repo's
  root, as the summaries' references are, not relative to the flow file, and has no `..`, `.` or leading `/`. A line
  that starts `%% kbl` and does not read binds nothing and is a problem the editor lists with its line; a second binding
  of a step is a problem and the first counts; past 200 bindings the rest are left out with one problem, as the other
  summaries keep their first entries. Only a `flow` doc may carry bindings, and it carries nothing else. The summary
  holds the bindings alone: the diagram itself is read only for the list form, so a diagram the reader cannot read
  still binds its steps. Ingest now reads `flow` docs, which it skipped before.
- The list form reads the diagram with an in-tree reader in `kbl-core` (`kbl_core::flow::read`, `flow_read` in wasm):
  `flowchart` and `graph` node ids, labels, edges and edge labels, subgraphs (whose ids are not nodes), and
  `sequenceDiagram` participants, messages and notes. It reads 256 KiB at most and stops at 200 nodes or 1,000 edges.
  Labels are text: quotes and backticks are taken off, HTML in a label is flagged and kept as its characters, and a
  label is cut at 256 bytes. A line it cannot read is listed by number and adds nothing. It names what it does not draw:
  `click`, `%%{init}`, front-matter `config`, HTML in a label, a sequence diagram's `link`, `links`, `properties` and
  `details`, and any other diagram type; the view then says "This diagram uses features KBL does not draw. Open on
  GitHub." with the link, and still lists what it read. Styling lines (`classDef`, `class`, `style`, `linkStyle`) are
  ignored, not flagged. A step bound to a node the diagram does not have is a problem only for a flowchart or sequence diagram
  within the bounds and with nothing unsupported, where the reader can tell.
- The overlay is `State::flow_steps` and `State::flow_overlays` in `kbl-core`: a step's items are those that link the
  file its binding names, in the flow doc's repo, with role `changes`, whatever section they name (each item's own
  section is shown), and each shows the stage, staleness and wait the fold records, in the graph's words and marks. The
  step's status is read from those stages alone: a closed item counts for nothing; any item blocked or waiting on a
  person makes the step blocked; all done makes it done; any held, in review or done makes it in progress; otherwise
  not started; and a step with no item, or whose file the feature does not link, has no items. Nothing is stored, so
  the overlay is the recorded status by construction, and a test walks hundreds of records and checks every step
  against the fold after each. The tracker's `docs/get` answers with the overlay as `flows`, and the page's own fold
  carries it on the feature page, so it moves with each record.
- The Artifacts tab has a Flowcharts section: each linked flow doc with its steps, the file and section each binds, an
  Open button for a linked file, and the items with their status as a word and a mark. It is painted from the page's
  fold in place, so a record moves a step without redrawing the forms around it. The tracker keeps no flow text, so the
  section lists the steps and links to the file on GitHub; the diagram's nodes, edges and the source show in the
  editor's Preview, which reads the open text with `Folder.flow_preview` on the page's fold and writes nothing. A flow
  has Text and Preview modes and no form. The palette's "Show flowcharts" opens the tab with the keyboard on the
  section; it has no key of its own.
- Lines, not UTF-16 offsets, locate a binding problem or an unread line, because the list form edits nothing in the
  text. The step statuses are `no_items`, `not_started`, `in_progress`, `blocked` and `done`; the plan named three, and
  the other two say what a step with no work or no started work is.

### What step 11 built

Where step 11 differs from the text above, the code is the source:

- `kbl-tool code-index --scip index.scip --commit <sha> --out <file>` reads the SCIP file with an in-tree reader
  (`kbl_core::callgraph::scip`), not a protobuf library: the workspace has none of its own and adding one is the repo
  owner's decision. It reads only the fields a call graph needs (documents, their paths and occurrences, and each
  occurrence's range, symbol, roles and enclosing range), skips every other field without looking inside, refuses
  groups, a varint over ten bytes, a length past the end and a string that is not UTF-8, and bounds the file (512 MiB),
  the documents (200,000), the occurrences (50,000,000) and each string (64 KiB). Nesting is fixed by the schema walk.
  A mutation fuzz test feeds it thousands of forged files and none panics.
- The graph rule: a node is a callable symbol (a SCIP method descriptor, ending `).`) with its definition's file and
  line; a reference inside a definition's span is a call from it, where the span is the definition's
  `enclosing_range`, or else runs to the next definition in the file. Local symbols, a repeated definition and a
  symbol over 256 bytes or with a control character are skipped, and the tool says how many. The rule reads the index
  alone, so the same index always gives the same file.
- The file is `index/<commit>.json`, not `.json.gz`: there is no deflate library in the workspace either. The 16 MiB
  limit counts the uncompressed file. `kbl_core::callgraph::parse` is the one check, in ingest, in the tracker and in
  the tool, and refuses with a code: `not_found`, `too_large`, `not_text`, `bad_syntax`, `bad_format`, `wrong_commit`,
  `too_many_nodes`, `too_many_edges`, `symbol_too_long`, `bad_node`, `duplicate_node`, `duplicate_edge` or
  `dangling_edge`. It never cuts a file.
- Ingest reads the file CI wrote for the default branch's head, once per head, from the `kbl-index` branch and only
  there, and only for a repo the worker serves. A file still missing is asked for again at the same head for up to 6
  polls, because CI writes it minutes after the push. It sends a checked file to `POST /v1/ingest/callgraphs?repo&commit`,
  where the tracker checks it again with the same function, stores it in the team cache by the digest of the whole
  file (in 1 MiB parts under a manifest, as artifacts are) with its counts, and answers the digest; the
  `code_index_read` that follows must name that digest, commit and counts (`no_such_index`). A failed read records its
  code once per commit, and a file still missing at a later commit is not recorded again. A failed read leaves the good
  one in force. The index's age shows as the commit read beside the head, not as a count of commits.
- `code_index_read` is per repo, not per feature: one file serves every feature in the repo. It is taken only for a
  repo an open feature names as its own or links code in, so search works before the first link.
- `item_code_linked` and `item_code_unlinked` carry the repo, and a link needs a repo the team's work names
  (`unknown_repo`). The person routes are `POST /v1/work/features/code/link` and `/unlink`, a triager's or above as
  wiring is. At most 50 symbols an item and 1000 a feature. Each change moves the feature's `code_version`, which is
  the `links_version` an analysis must match.
- The analysis is per feature and repo, so `code_analysis_read` carries `repo`. `kbl_core::callgraph::analyse` is the
  pure function: an edge "B waits for A" where a symbol B links calls a symbol A links in one or two calls, by the
  shortest call path with ties broken by symbol order; no edge between two items that link a symbol in common, which
  get an overlap instead, as two items that change one doc do; and no edge from a symbol the index lacks, which the
  slice lists as not in the index. Each walk out from a linked symbol is bounded, and the slice keeps the call path of
  each edge, the nodes out to two calls (300 at most) and the calls between them (1000 at most), with counts of what it
  left out. The page says to narrow the links when anything was left out.
- Ingest stores the slice (`POST /v1/ingest/slices`) before it writes the record, and the tracker refuses a record
  whose slice is not stored or whose feature, repo, index and call-path pairs differ from it (`slice_mismatch`). The
  fold refuses an analysis for links or an index that have moved on (`not_current`), and one already in force goes inert
  the moment either moves, so a stale analysis holds nothing.
- Code edges are derived edges through the same function as the doc edges (`Rule::Calls`): explained, dismissable,
  skipped if they would close a cycle, and counted against the 20 per item. When a doc rule and a code rule give the
  same pair, the doc reason is kept. Overlaps are computed for open items, not ready ones, as doc overlaps are.
- `kbl-tool code-edges --index <file> --links <file> [--slice <file>]` prints the record ingest writes for the same
  files. One fixture (`core/tests/callgraph`) is the tool's expected output and ingest's: the tool's test compares its
  output with it, and ingest's test serves the fixture as the head's file and compares the record it writes, byte for
  byte, with the same file.
- Accepting an analysis agent's `item_code` proposal now links the symbol, naming the proposal, under the link route's
  checks, its repo rule (`unknown_repo`) included; `not_yet` is kept for logs folded by an older build. `POST /v1/work/docs` answers `code_index` with each repo's commit in force or the
  read's error, the links and the overlaps. The agent gets no symbol search: it proposes and a person checks.
- Symbol search (`POST /v1/work/features/code/symbols {feature, repo, query}`) matches the start of the full symbol or
  of its short name (`orders/retain()`), because nobody types a SCIP package and version. It is a viewer's or above,
  at most 50 results, 60 searches a minute a person (`429` after), with the two newest parsed graphs kept in memory.
  `.../code/slice {feature, repo}` reads the stored slice of the analysis in force.
- The Artifacts tab has a Code section, not a call-graph tab: per repo the graph in force or why the last read failed,
  whether the code edges are current, the links with Remove, the overlaps, and a form to link an item to a symbol with
  the search. Show call graph draws the slice with the dependency graph's boxes, placed by `slice_view` in `kbl-core`
  (callees left of their callers, linked symbols marked), and lists each edge's call path, every call and the symbols
  not in the graph in words under it. The form's repo is one the section lists: the feature's own and those it links.
- A CI example for the job that writes the file is in [ingest-setup.md](../ingest-setup.md#code-index-for-the-call-graph).

### What step 12 built

Where step 12 differs from the text above, the code is the source:

- The metrics are five series per team in `tracker/src/tracker/doc_metrics.rs` ([metrics.md](../metrics.md#tracker)):
  `kbl_tracker_feature_docs` by kind, `kbl_tracker_derived_edges` by state (`applied`, `skipped`, `omitted`,
  `dismissed`), `kbl_tracker_link_proposals` by what and state, `kbl_tracker_link_proposal_wait_seconds` by what and
  outcome, and `kbl_tracker_doc_saves_total` by outcome. The gauges are set with the fold gauges from the local fold,
  over every feature of the team, closed ones too, so a scrape sees what the log holds. No series names a feature: the
  threats row's "per team and feature" would put feature ids in labels, which the feature series already refuse.
- "Proposals accepted and rejected by kind" are the analysis agent's link proposals, the ones this design adds; ruling
  proposals stay in the feature acts. The time a proposal waited is a histogram, so p50 and p85 come from its buckets
  (1 minute to 4 weeks, `*_wait_seconds` in `kbl-metrics`), and it is recorded when a person accepts or rejects, from
  the proposal's `at_ms`. A confirmed proposal waited for no person and is not recorded.
- Saves count by how they ended: `saved`, or the `doc_save_failed` code (`conflict`, `no_access`, `no_grant`,
  `expired`, `refused`); the plan's `doc_saved` is `saved`. A save a person cancels at GitHub writes nothing and is
  not counted, and a refusal before GitHub (a base that is not the pull request's head, a rate limit) is an answer to
  the call, not a save.
- The doc acts (`doc_link`, `item_doc`, `edge_add`, `analysis_accept` and the rest) were already counted under
  `kbl_tracker_feature_acts_total`; [metrics.md](../metrics.md#tracker) now lists them.
- How often a YAML node falls back to Text mode is not counted (see [Open questions](#open-questions), 3).
- The restart test (`tracker/src/tracker/tests/analysis.rs`) folds a log with docs of three kinds, reads with an
  error, a rel, item links, a hand edge, accepted and rejected proposals, code links, a call graph, a code analysis
  and two saves, and checks that the docs page, the agent's read, ingest's feature list, the code slice and the
  feature page are the same after two restarts.
- `dev/check-spec-editor.mjs` runs in CI's stack job after the features check, with the real `kbl-ingest` and a
  stand-in GitHub served by the script (`dev/lib/spec-editor.mjs`, whose fixtures and stand-in are unit tested in
  `dev/lib/spec-editor.test.mjs` with no stack). It checks ingest's reads at the default branch's head (a model
  nested past 64 levels, an API past 50,000 nodes but under 256 KiB, a design over 256 KiB, a billion-laughs YAML,
  a hostile Markdown file and a hostile Mermaid file), the flow overlay, a cycle through a one-hop and a same-doc
  derived edge, forged call graphs on `kbl-index` and sent to the tracker, a forged `code_index_read`, and a save into
  a branch someone else moved. It cannot draw the Markdown or a diagram: that is the dashboard's browser check, which
  runs the hostile preview and the flow views.
- The text above now says what was built where the build differs in a way a reader would rely on: the status line,
  what the editor opens, its keys, conflicts, the parse limits (aliases are never expanded), the rendering libraries
  (no CodeMirror, `pulldown-cmark`, `saphyr`, `similar` or Mermaid; net new browser dependencies: none), the
  flowcharts (a list form, nothing drawn), the call-graph file (`index/<commit>.json`, not compressed), the Threats
  rows for parsing, Mermaid files and metrics, the Metrics section, and open question 3. The step sections above
  keep the rest: no three-way merge or conflict view, confirmed edges are not hard edges, no person MCP tool
  `feature_docs`, proposed edges are not drawn on the graph, and the call graph is a section, not a tab.
