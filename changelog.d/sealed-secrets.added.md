Repository access from the dashboard. An org admin pastes a GitHub token, or a GitHub App's id, installation and
private key, under Settings > Sources > Connections > Set access. The page seals it in the browser to the worker
group's registered keys, the tracker keeps only the sealed copy, and running workers pick it up with no restart
([ingest setup](docs/ingest-setup.md#a-token-pasted-in-the-dashboard)). `kbl-ingest key` makes a worker's key.
