Rules checks mapped to CI checks (format 36). `rules_set` takes `ci`, which names the CI check that
runs each of its `checks` (`POST /v1/work/rules` takes it too). A request is `merge_ready` only once
every mapped check has passed in the check evidence on the reviewed head, so an agent saying it ran
a check is no longer what a merge rests on. See `docs/work-tracker.md`. The new golden `wasm/golden/format_36` replays rules with a CI mapping, a mapping refused as
`bad_check`, and a request that becomes ready once its mapped check passed.
