`dev/local.sh` makes a durable local installation beside the disposable quick start: `init`, `start`, `stop`,
`status` and a confirmed `reset`. The control plane keeps its metadata in a one-member Raft group on a volume, the
stack's files live outside the checkout in `~/.local/share/kbl/<name>`, and images are pinned at `init`.
`dev/check-restart.mjs` is its restart drill: a question, a held item and a proposal each come back once after a restart.
