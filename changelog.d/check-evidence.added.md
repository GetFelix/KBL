Check evidence on the head commit (format 35). Ingest records each counted check's result on a pull
request's head, `passed`, `failed` or `not_run`, from GitHub check runs and statuses and from GitLab
pipeline jobs, as `check_evidence` that only the tracker writes. A review verdict names the head it
read (`work_verdict` takes `head`), `merge_ready` needs green evidence on that head, and a push that
goes green after a merge verdict opens one fresh final review. See `docs/work-tracker.md`. The new golden `wasm/golden/format_35` replays a log with check evidence, a stale-head verdict and
a re-review after a push.
