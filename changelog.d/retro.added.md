Retro items from repeated failures (`format_40`). The fold counts each repo's
failed or sent-back attempts, rework, summaries marked not accurate, review
findings of one severity, failed rules checks and refusals, and once a repo
reaches 5 of them since its last retro it opens one `retro` item for it, at the
lowest tier. A person changes the threshold or turns retros off with
`POST /v1/work/retro`. The retro's agent reads the signals through
`work_context`, never a holdout scenario, and proposes one change with
`work_retro_propose`: a rules text, a new check with its CI check, or a
procedure edit. A person accepts it with `POST /v1/work/retro/accept`, which
makes a rules or check change the repo's rules, so the next claim carries the
new version, or rejects it with `POST /v1/work/retro/reject`. The `kbl-retro`
procedure ships with the others, and pools take `retro` work.
See `docs/work-tracker.md#retro`.
The new golden `wasm/golden/format_40` replays a repo whose threshold is
lowered to two, a failed release and a give-up opening a retro, a proposal
from the wrong agent and an accept from an agent refused, and a person's
accept becoming the rules a later root is built under.
