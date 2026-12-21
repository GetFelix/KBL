Ingest keeps its state per source (`ingest/state/{source}`, 4 MiB each) and splits the old blob on first start. The
writes of a leased worker carry its lease epoch and are refused without the current one, and each poll writes
`ingest/status/{source}`. Upgrade the tracker first; see `docs/upgrades.md`.
