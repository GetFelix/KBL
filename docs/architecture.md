# Architecture files

A repo describes its own architecture in YAML files under `architecture/`, and
the people and agents who change the code keep them current in the same pull
request. KBL reads them to draw the architecture map and to show where each
piece of work fits. KBL's own files are in [architecture/](../architecture/).

The files hold what an indexer can't work out: what the parts are for and which
ones depend on which. They go from the whole system down to the code, so the
map can be drilled into all the way to a method's signature.

## Levels

The first three levels are [C4](https://c4model.com)'s; the rest are code.

| Kind | Is | Sits in |
| --- | --- | --- |
| `system` | The whole software; the root, from a file's `name`. | |
| `container` | Something that runs or ships on its own: a service, an app, a crate. | the system |
| `component` | A part of a container with one job. | a container |
| `module` | A file or namespace of code. | a component or module |
| `interface` | A trait, interface or protocol. | a component or module |
| `model` | A type that carries data: a record, a row, a message, a schema. | a component or module |
| `type` | Any other type: an enum, an alias, a type with behaviour. | a component or module |
| `function` | A free function. | a component or module |
| `method` | A function on an interface, model or type. | an interface, model or type |

## Format

Every file starts with `format: kbl-architecture/1`. One file names the system
with `name` and `about`; any other file that names it must agree. A file may
start with `in: <id>` to add elements under one another file declares, so each
container can have its own file.

```yaml
format: kbl-architecture/1
in: core
elements:
  - kind: component
    id: work-fold
    name: Work fold
    path: core/src/work_fold.rs
    about: The fold from work.events to item state.
    uses:
      - core/graph
      - to: core/overlap
        about: Finds items that will touch the same files.
    elements:
      - kind: model
        name: State
        elements:
          - kind: method
            name: apply
            signature: "pub fn apply(&mut self, offset: u64, rec: &WorkLogged)"
```

An element takes these keys, and no others:

- `kind` and `name`, always.
- `id`, its own part of the full id; the name when it has none. Letters,
  digits, `_`, `-` and `.`. The full id is the parent's full id, `/`, and this,
  as in `core/work-fold/State/apply`.
- `about`, a sentence or two on what it is for.
- `path`, from the repo root; a directory ends in `/`. Without one, an element
  lives where its parent does.
- `symbol`, for an interface, model, type, function or method whose declared
  name differs from `name`.
- `signature`, for any declared kind: a function's or method's full
  signature, or the head of a type's declaration, as `pub struct State` or
  `pub trait Source: Send + Sync`.
- `uses`, other elements by full id, each a bare id or `{to, about}`. A use
  that is meant to come and is not in the code yet adds `state: planned`.
- `elements`, what it holds.
- `state`, only on a container, component, module or interface: `planned`
  for a part meant to exist and not built yet, or `retiring` for one on its
  way out. Nothing on disk is checked for a planned part, so it needs no
  `path`, and what sits inside it is planned too; a retiring part keeps every
  check and should gain no new uses.

### Rules

Any file may hold `rules`: which parts must never use which.

```yaml
rules:
  - deny: core
    uses: [tracker, ingest, mcp]
    about: kbl-core is the shared library; services depend on it, never the reverse.
```

`deny` and `uses` are each a pattern or a list of up to 20, matched against
full ids: `*` stands for one segment and `**` for any number, so `core/*` is
each component of `core` and `core/**` is `core` and everything in it. A rule
covers the elements its patterns match and everything inside them, the way
links are lifted, so `deny: core` holds for a method deep in `core` that uses
something deep in `tracker`. All the files hold at most 200 rules, each
pattern at most 200 bytes. A pattern that matches no element is a problem,
so a stale rule shows.

## The check

`kbl-tool arch check` reads the files against the checkout and fails when:

- a file isn't valid, names an unknown key, or puts an element in a level that
  can't hold it;
- an id is declared twice, or `uses` or `in` names one no file declares;
- a `path` is not in the repo, or is a directory without the trailing `/`;
- an interface, model, type, function or method isn't declared in its file.
  In code files the name must follow a declaring word (`fn`, `struct`,
  `trait`, `class`, `interface`, `def` and the like); in any other file, such
  as a JSON schema, it must appear as a word.
- a `signature` is no longer in its file. Spaces and line breaks don't count,
  nor the trailing comma a formatter adds when it wraps a list, so a
  signature written on one line matches the same function wrapped over five.
- a `uses`, planned or not, breaks one of the `rules`.

A change could add a forbidden link and delete the rule in the same commit,
so `--rules-from <ref>` holds the checkout's `uses` against the rules in the
files at a git ref instead of its own. CI runs it on every pull request with
the pull request's base, so a rule a change adds or drops counts only once it
has merged. `kbl-tool arch calls --strict` also fails on a call between two
parts that a rule forbids, whether or not a `uses` declares it; a planned use
covers no call and is not reported as unbacked.

CI runs it on every pull request. `kbl-tool arch show` prints the files as one
tree in JSON, as KBL reads them.

## The map

The app's Architecture page (under Plan) draws a repo's files one level at a
time. The frame is the element you are in and holds its parts; within it, a
part that uses another sits to its left. What uses the element from outside
stands left of the frame and what it uses right of it, drawn dashed. Links are
lifted the way C4 draws them: a method in `kbl-app` that calls a method in
`kbl-tracker` shows as one arrow between the two containers at the top, and
between the two components a level down. Select a box to see what it is, its
path with a link to that file on GitHub at the commit the files were read at,
its signature and what it links to; open it to go down a level, and the
trail above climbs back. On a phone the level is listed.

Parts sit in columns by the longest chain of `uses` to their left; when two
parts use each other, one of the two links is left out of that count, so a
cycle keeps them side by side. A link that would cross another box runs along
the gap between two rows, and links that share a gap sit a few pixels apart.

A part the files mark `planned` is drawn as a ghost, faint with a dotted
outline and "Planned" in its first line, and a planned link as a thin dotted
line with an open arrowhead. A `retiring` part is hatched and says "Retiring".
A link that breaks one of the files' rules is thick, in the error colour,
with a ⊘ on it and the rule in its text, and each box that holds a broken
rule, at any depth, carries a ⊘ badge with the count, so the way down to it
shows at every level. **Target** in the bar shows the Actual system (nothing
planned), Both (the default) or the Target (what is built and named by
neither state faded), and is kept in the address. A selected part lists the
rules that say what it must not use; a line under the summary counts what
is planned, retiring and broken at this level. The repo list counts each
repo's broken rules beside its problems.

A link an open request adds between components that no person has covered
yet is not in the files on the default branch, but the map draws it anyway,
between the boxes that hold its two ends, as a dashed warning line marked
"needs a ruling", whether or not its box is selected. Below the map each such
link is listed with the item that adds it
([structural changes](work-tracker.md#structural-changes)).

`kbl_wasm::architecture_level` cuts a level out of the tree that
`kbl-tool arch show` prints; the app asks the tracker for that tree with
`POST /v1/work/code/architecture` and the built-in log carries KBL's own.

![The top level of KBL's own files](design/img/architecture-map.png)

![Inside the work fold: what uses it on the left, what it uses on the right](design/img/architecture-map-component.png)

## Where the map reads them

Nobody uploads the files: ingest reads them from each repo it serves. At the
default branch's head it lists `architecture/` (and up to 16 directories
under it) and reads every `.yaml` and `.yml` file whose path is plain
segments at most four deep, which is also what `arch check` accepts. It looks
at two repos a poll, in turn, and only when the head has moved; when the
listing's names and git ids are the ones it read last, it reads and sends
nothing. A repo needs only the Contents read that docs and call graphs already
use.

Ingest sends the files' text to `POST /v1/ingest/architecture`. The tracker
parses them with the same `kbl_core::architecture::parse` the tool uses, so a
file the tool would refuse is refused the same way, and keeps the tree and up
to 100 problems for the repo in place of the last read. The parse refuses a
file with a YAML alias or nesting deeper than 32 levels before loading it,
since the files come from anyone who can push. The files are the record,
and the map shows the commit it read them at. From format 58 a read whose
tree differs from the last also goes on `work.events` as
`architecture_changed`, with what was added, removed, moved and edited and
the `uses` links that came and went, so the map's history can be read back
and set beside the merges that made it
([architecture history](work-tracker.md#architecture-history)).

From format 61 ingest also sends the files at a request's head, and the tracker records what the request does to the structure: a new link between components, a component added, removed or moved. Such a request is high lane, never merges by its lane, and waits for a person to approve each new link ([structural changes](work-tracker.md#structural-changes)).

`POST /v1/work/code/architecture` with `{}` lists the repos with a tree, each
with the source it was read from, that commit and a count of problems; with `{"repo": "owner/name"}` it
answers that repo's tree and problems, which the map draws, and from format
58 `history`: how many changes the repo has on the log and the last one,
and from format 62 `drift`: the last [count](#drift) with its parts, its
recent totals and the total when the station's last pass closed.
`POST /v1/work/code/architecture/history` reads the changes themselves.
`kbl-tool arch history` sends a repo's files at each commit of its git
history first, so the history starts with the repo rather than with the
format raise ([backfill from git](work-tracker.md#backfill-from-git)).

## Where work fits

The map also shows where each open item lands. An item names what it will
touch in its `files` entry, and a review or index links it to symbols; the
map puts it on the innermost element each of those falls in.

- A file goes to the element whose `path` is that file, or holds it. A
  directory goes to the innermost element that holds every element under it,
  and `./` (the whole repo) goes to the system.
- A code link goes to the declared element (type, method, function and the
  like) whose name is the symbol's last name. When the symbol names its owner,
  as `State#work_map().` does, an element under that owner wins; when several
  still match, the item goes to the element that holds them all, unless that
  is the system, which says nothing.
- An item that lands on an element and on something inside it keeps only the
  inner spot. It keeps at most 8 spots, and the map places at most 400 items
  of a repo and counts the rest.

Every box shows how many open items sit in it or under it, and the selected
box lists them. Choosing an item marks every box that holds one of its spots,
and the banner climbs to each spot. The work map's detail has a Where it fits
button that opens the item's repo here with the item marked. Items that land
nowhere are listed under the map with the reason: no files entry and no code
links, or files that no element holds, which usually means the files are
missing a part.

`kbl_core::architecture::Architecture::place` does the placing, on the work
`State::architecture_work` reads from the fold, and the app asks
`Folder::architecture_places_json` for it. It adds nothing to the log.

The agent holding an item is given the same placing: `work_context` carries
the item's spots with their parent, parts and neighbours, and the claim names
the spots in its purpose
([the architecture slice](work-tracker.md#the-architecture-slice)). The item
panel shows people the same slice under "What the agent was given", and each
box opens the map at that part.

![KBL's open work on its own map](design/img/architecture-place.png)

![One item marked: the boxes that hold its spots](design/img/architecture-place-focus.png)

## Where work struggles

Merged work leaves the map, but what came of it doesn't have to. For the
roots a repo merged in a window, the map can count, per element, how many a
later request reverted, how many deploys rolled back, how many `rework`
items they drew, how many fix checks and attempts that never finished sat
under them, and how many a later merge changed again within 14 days (a
follow-up, the same rework the [baselines](work-tracker.md#baselines)
count).

- A root is placed by the paths ingest read on the request that merged, or
  its `files` entry when there are none. Path evidence stops at a component
  or module: a type, function or method gets counts only from a code link.
- A root whose paths ingest cut short lands on the system. A root whose
  paths no element holds any more is counted as moved, and one with no paths
  and no code link as unplaced.
- Counts roll up: a root counts once on every element it lands in and every
  element above it, however many of its files the element holds.
- Rates mean something only from 5 merges in an element; below that only the
  counts are given. At most 2,000 roots of a repo are read, newest first,
  and the rest are counted.

On the map, **Heat** in the bar turns this on. Pick what it counts (reverts
and rollbacks, rework items and fix checks, merges changed again, or failed
attempts) and the window (30 or 90 days); both stay in the address, so a
heated view can be shared. Each box takes one of four steps of one warm hue,
and its second line says the rate in words, such as "reverted 31% of 16",
with a step glyph in the corner, so colour is never the only sign. A box
with fewer than 5 merges is hatched and says "too few merges". The detail
lists a selected box's counts and the roots behind the measure; with nothing
selected it lists the three hottest parts inside, each a button that opens
it. The list view sorts the parts inside hottest first.

Hotspots rank parts of the code, never people or agents: no count is broken
down by holder. `Architecture::hotspots` counts what
`State::architecture_done` reads from the fold, and the app asks
`Folder::architecture_hotspots_json` for it. It adds nothing to the log.

## Keeping the files true

The files only help while they match the code, so `arch check` proves the
names in them still exist and `kbl-tool arch calls` checks what they leave
out. It reads a call graph (`--index` with a `kbl-callgraph/1` file, or
`--scip` with an index such as `rust-analyzer scip .` writes) and puts each
file and symbol under the part that holds it:

- a file goes to the innermost component or module whose path is the file or
  holds it; a Rust file in `x/` also goes to the part for `x.rs`;
- a symbol goes to the declared type, method or function with its name in
  that file, preferring one under the symbol's owner, and otherwise to the
  file's part.

It then reports:

- **Calls with no `uses`**: a call from one part to another where no `uses`
  between them, or between the parts that hold them, covers it. Each line
  names the two parts where they part ways (the children just under what
  they share), how many calls there are and up to three of them. Calls made
  from tests are left out, and so are calls inside one component between its
  own functions.
- **Files with code no part describes**: source files only a container or the
  system holds. Tests, benches, examples and crate roots are left out.
- **`uses` no call backs**: links between parts that both have indexed code
  but no call between them. These are listed and never fail the run, since
  HTTP calls and links through a type alone don't show in a call graph.

It also lists the types whose methods other parts call that no file
declares, most reached first, with the file each is in. These are the
interfaces and models a reader of the map would look for; the list is a hint
and never fails the run, since a small helper type may be fine left out.

`--strict` fails on the first two lists and on calls the [rules](#rules) forbid;
`--json` prints the result for scripts.
Workers run both commands when they change code: the fix and rework
procedures say to keep `architecture/` true in the same change, triage
records a `files` entry for each item so the map can place it, and review
treats a missing update as a finding. CI runs `arch check` in the `rust`
job and `arch calls` in its own; see [the gate in CI](#the-gate-in-ci).

![KBL's containers after the files caught up with the code](design/img/architecture-calls-top.png)

![Inside ingest: links that would cross a box run along the gaps between rows](design/img/architecture-calls-ingest.png)

![An interface with its signature and a link to its code](design/img/architecture-types.png)

### The gate in CI

KBL's own CI has an `architecture` job. It indexes the checkout with
`rust-analyzer scip .`, then runs `kbl-tool arch calls --strict` on that index,
so a change that adds a call between parts with no `uses`, a file no part
describes or a call the rules forbid shows in the job. The JSON report is kept
as the run's `arch-calls` artifact, and the text report is the job's summary.
The job is separate from `rust` so the index's build doesn't count against that
job's timeout.

For its first week the strict step only warns: the job passes and leaves a
warning, while open branches catch up. After that the step fails the job and
the job joins `CI ok`.

On a push to `main` the same job writes the call graph with the workspace's own
`kbl-tool code-index`, and a second job, the only one allowed to write, commits
it to `kbl-index` as [other repos do](ingest-setup.md#code-index-for-the-call-graph),
so KBL's ingest reads KBL's own calls. A run whose commit is no longer `main`'s
head writes nothing, so an older run can't replace a newer file.

### Drift

The tracker counts the same things on its own, so a repo's drift has a
history. Ingest already sends it each repo's architecture files at the default
branch's head, and for a repo that has them it also reads the call graph CI
wrote to `kbl-index` for that head, one repo a poll, with the same retries as
a feature's index. Whenever the tracker holds both for the same commit, the
one that arrived second runs the count `arch calls` makes and, if a count
moved since the repo's last one, writes `architecture_drift` (format 62).

The record holds counts and part ids only, never a symbol, an example or a
file path: the graph's calls, those between parts, and for each outermost part
(the element just under the system, or the system itself for a file only it
holds) the links with no `uses`, the calls they carry, the files no part
describes and the `uses` no call backs. A link counts where it starts. At most
64 parts are listed, by id, and the rest are summed into `other`. Only the
tracker writes it, once per commit; an agent's is refused, since the count is
about the code agents write.

The fold keeps each repo's last drift and its last 90 totals, oldest first, for
a trend, and the last record's parts. Older per-part counts stay on the log.

The map's station line says what the last count found ("Drift at abc1234: 3
links and 1 file to add."), with a small line over the recent counts and its
trend in words beside it: since the last pass when one has closed, otherwise
over the counts kept. Each outermost box with links or files to add carries a
`+n` badge next to its open-work badge, and its label says the same in words.

When the links and files to add rise above their count when the repo's last
[station](#the-station) pass closed, the fold opens a pass with reason `drift`
that names the parts whose count rose, at most one a repo a day and under the
station's usual limits.

### A first draft

A repo with no files starts from `kbl-tool arch draft`, which reads the same
call graph (`--index` or `--scip`) and prints a first `architecture/` file:
the system, named from `--name` or the checkout's directory, and one
container per top-level directory with code. When all the code sits under
one directory, such as `src/`, it groups one level deeper, down to three.
Each container gets a `uses` for every container it calls, the most called
first, with the count and one call that isn't from a test. The `about`s are
left for a person or agent to write, and a container with many symbols is
the place to split into components. It refuses to run where `architecture/`
already exists, since `arch calls` is the tool there.

### The station

Workers keep the files true inside ordinary work, which misses a repo with
no files and drift nobody's change touched. The [architecture
station](work-tracker.md#architecture-station) opens an `architecture` item
for those: a first draft when ingest finds no files, a sweep every 7 days
once the head moved, a pass when the tracker's [drift](#drift) count rises
above the one at the last pass, and a review whenever a person presses
Review on the Architecture page. Its agent runs these commands and opens a pull request
that touches only `architecture/`.

## Why this format

C4 tools' formats (Structurizr's DSL and workspace JSON, LikeC4) stop at
components, and need their own parsers. SCIP and LSIF describe code to the
symbol but are generated by indexers, not written by hand, and say nothing
about what a part is for. So the levels and names here are C4's, the code
levels follow what an indexer would call them, and the file is plain YAML that
anyone can edit and review in a diff.
