Holdout acceptance scenarios (`format_37`). A person sets up to 20 named
scenarios on a root or a feature with `POST /v1/work/scenarios`; the text stays
in the `scenarios_set` record and no agent that worked on the tree can read it.
Green check evidence after a final review opens one verify review per root,
request and head, claimed under the review authorship exclusion. Its holder reads
the scenarios with `work_scenarios`, follows the `kbl-verify` procedure and
records `passed`, `failed` or `unknown` for each with `work_scenario_result`. A
failure opens a fix that names the scenario only, `merge_ready` needs every
scenario to pass on the reviewed head, and a push to a new head opens a fresh
verify review.
See `docs/work-tracker.md`. The new golden `wasm/golden/format_37` replays a
verify review that a failed scenario blocks, its fix, and a fresh verify review
after a push.
