CI can confirm a fix's revert check (format 64). `kbl-tool revert-check` runs a
test with the change reverted and again at head, `kbl-tool mutation-gate` reads
a mutation report, and `docs/ci/` has jobs for GitHub Actions and GitLab CI. A
person can require either per risk lane with `POST /v1/work/verification`, and
the app says whether a check is verified by CI, claimed only or failed. See
docs/work-tracker.md, "Verified tests". The golden states of `every_record`,
`format_6` and `format_7` gain `revert_tests` on attempts with a revert check,
`every_record` gains a `verification_set`, and `format_64` is new.
