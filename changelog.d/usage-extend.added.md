Usage charged as claims are extended (`format_41`). An agent gives
`work_progress` a `usage`, what each model used since its claim, and `kbl-mcp`
sends the latest with every extension of the claim. The tracker logs a rise as
`usage_reported`, at most once a minute per claim, and the fold charges it
against the root's budget then; a repeated or lower count charges nothing, and
`work_complete` and the other reports that end a claim pay only the rest. Once
the root's cost budget is spent, the next `POST /v1/work/extend` answers `409`
with `why: over_budget`, the tracker releases the claim without using a try,
and the root waits in Needs you as over budget until a person raises it.
See `docs/work-tracker.md#usage-as-the-claim-goes`.
The new golden `wasm/golden/format_41` replays a report refused before the
raise, an agent's report refused, a repeat and a lower count charging nothing,
a rise that spends the budget and the tracker's over-budget release, and,
after a person raises the budget, a completion that pays only the rise over its
extension's report.
