Work procedures for every station a pool can staff: `kbl-review`, `kbl-fix-main`, `kbl-spec-update`,
`kbl-rework`, `kbl-analysis`, `kbl-split`, `kbl-question`, `kbl-test` and `kbl-resume` ship beside the
first five, so a supervised pool with no `kinds` takes every kind the tracker or the fold creates.
`supervise_start` takes `review_tiers`, the reviewer tiers a pool's workers review; a pool whose
`kinds` name `review` without them is refused. See `docs/design/supervise.md`.
