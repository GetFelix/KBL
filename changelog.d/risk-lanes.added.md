Risk lanes in shadow mode (`format_38`). A person sets a repo's lane rules with
`POST /v1/work/lanes`: globs over changed paths and labels that put an agent's
pull request in the low, medium or high lane, and the lane of a path no rule
matches, high unless set. Labels can only raise a lane, and CI configuration
paths are always high. Ingest records each open request's changed paths and
labels from GitHub pull request files or GitLab merge request diffs as
`pr_changes`, capped at 300 paths; a cut list, or none for the current head, is
high. The item read shows a root's lane, why, and whether a low-lane auto-merge
would take it; a merged root keeps both, and `GET /v1/work/metrics/lanes`
counts them per lane. Nothing merges, arms or changes `merge_ready` because of
a lane.
See `docs/work-tracker.md`. The new golden `wasm/golden/format_38` replays a
repo's lane rules, a request moving between lanes as its paths and labels
change, and its merge keeping the lane it had.
