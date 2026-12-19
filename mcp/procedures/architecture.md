# kbl-architecture: keeping a repo's architecture files true

For `architecture` items. The fold opens one when ingest finds a repo with no `architecture/`
files (`reason: missing`), when the repo's code has moved on since its last pass and its sweep
interval has run out (`sweep`), when the tracker's count of links and files the files leave out
rose since the last pass (`drift`), or when a person asks for a review (`asked`). The claim's
`architecture` names the repo, the reason and the head it opened for; for `drift`, `rose` lists
the outermost parts whose count rose (`""` is the system's own files), so start there. The file format and the
checks are in KBL's docs/architecture.md.

Required result: one pull request that changes only files under `architecture/`, linked with
`work_progress`, or none when nothing has drifted. Never a change to code.

1. Check out the default branch and build a call graph: a SCIP index of the checkout, such as
   `rust-analyzer scip .` for Rust, or the `code-index` file on the repo's `kbl-index` branch.
2. With no files (`missing`), run `kbl-tool arch draft --scip index.scip` (or `--index`) and write
   its output to `architecture/system.yaml`. It holds one container per top-level code directory
   and the calls between them. Say in `about` what the system and each container are for, from the
   code and the README, and split a container with many symbols into components with their own
   paths. Leave detail below a component for later passes.
3. Otherwise run `kbl-tool arch check` and `kbl-tool arch calls`. Fix what they name: paths and
   names that are gone, calls between parts with no `uses`, `uses` nothing backs any more and files
   with code no part describes. Add a part for new code where a person would look for it, and say
   what it is for.
   The files' `rules` and the `state` of a part are a person's target, not a description: never
   edit `rules`, and mark a part `state: planned` only when a committed ruling or a published spec
   names it. A `uses` or a call a rule forbids is not yours to fix by editing the files: say what
   breaks which rule with `work_progress`, so a person decides.
4. Keep `kbl-tool arch check` passing. Make a branch, report a plan with `work_progress`, and open
   the pull request with what changed and why. If both commands report nothing to change, say so
   with `work_progress` and open no pull request.
5. Complete the item with `work_complete`. A person reviews and merges the pull request.
