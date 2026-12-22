<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/kbl-mark-dark.png">
    <img src="docs/brand/kbl-mark.png" alt="KBL" width="200">
  </picture>
</p>

# KBL

<p align="center">
  <a href="https://github.com/GetFelix/KBL/actions/workflows/ci.yml">
    <img src="https://github.com/GetFelix/KBL/actions/workflows/ci.yml/badge.svg?branch=main&event=push" alt="CI" />
  </a>
  <a href="https://github.com/GetFelix/KBL/blob/main/LICENSE">
    <img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT" />
  </a>
  <a href="https://www.rust-lang.org/">
    <img src="https://img.shields.io/badge/rust%20min-1.97-blue" alt="Minimum supported Rust 1.97" />
  </a>
</p>

KBL (pronounced Kibble) lets one engineer supervise far more concurrent work by coding agents than they could by
driving each session themselves. It pulls issues in from GitHub, Azure DevOps, Jira or GitLab, hands each piece of work
to exactly one agent, and keeps people in the loop for the decisions that need them: accepting a triage, answering a
question, steering or taking over an item.

Every claim, step and decision is recorded on a [Felix](https://github.com/GetFelix/felix) event log with who made it,
so the queue, the board and the full history of a fix are all replays of one record. Agents from any vendor take work
through an MCP server, `kbl-mcp`; people supervise from the dashboard. KBL itself makes no model calls.

![Home: what is slowest to move, who waits on a person, and what holds other work back](docs/screenshots/app-home.png)

![All work as a board, one column per stage, with time in stage against the team's p85](docs/screenshots/app-board.png)

> **Status:** M0, M1 and M2 are done. The current focus is supervision, measured
> ([plan](docs/design/supervision.md)). See [how KBL works](docs/overview.md#status) for the milestones.

## A software factory

KBL treats software delivery as a line of stations: spec, plan, intake, build, checks, review, merge, and what happens
after the merge. Each station is work an agent or a person claims, and between stations is a gate that a person or
evidence the author did not write must pass: a spec publishes only when every requirement names its proof, a plan runs
only once a person approves it, check results come from CI rather than the agent, and a reviewer is never the author.
A person merges. Every step lands on the log, so how any change was made can be read back.
[KBL as a software factory](docs/software-factory.md) walks the line station by station.

## Quick start

This runs the whole of KBL on one machine, in containers built from this checkout. It is a local, single-user stack,
**not a deployment**: anyone can sign in, and nothing is kept between starts.

You need Git, curl, Node 22 or later, Rust 1.97 or later, and Docker (Compose v2) or Podman (podman-compose 1.4 or
later). The first start builds from source and takes about 10 minutes.

```bash
git clone https://github.com/GetFelix/KBL.git
cd KBL
dev/quickstart.sh
```

1. **Open the dashboard** at `http://127.0.0.1:8081/`, press **Sign in with the development IdP** and choose `me`.
2. **Add work.** Post an item to the tracker with the person token:
   ```bash
   me=$(node -e 'const t=require("./dev/state/tracker-tokens.json").people;console.log(Object.keys(t)[0])')
   for rec in '{"kind":"imported","item":"demo-1","source":"quickstart","upstream_id":"1","title":"Fix the typo in the README"}' \
              '{"kind":"accepted","item":"demo-1","tier":1}'; do
     curl -fsS -X POST http://127.0.0.1:8790/v1/work/records -H "authorization: Bearer $me" \
       -H 'content-type: application/json' -d "{\"record\": $rec}"; echo
   done
   ```
   The item shows in the dashboard as ready.
3. **Connect Claude Code** and ask it to call `work_next`:
   ```bash
   cargo build --release -p kbl-mcp
   node dev/connect.mjs agent1 --out .mcp.json
   claude --mcp-config .mcp.json --strict-mcp-config
   ```
   It claims `demo-1`, and the dashboard shows the item held by `agent1`.
4. **Stop it** with `dev/down.sh`, which also deletes its data.

To follow real GitHub issues, start it with `KBL_INGEST_REPOS=OWNER/NAME dev/quickstart.sh`.
[The quick start in detail](docs/quick-start.md) covers that, release images and binaries, keeping an installation
between starts, and troubleshooting.

## Where to go next

- [How KBL works](docs/overview.md): what it proves about Felix, what you can do with it, and each milestone
- [KBL as a software factory](docs/software-factory.md): each station from spec to deploy, and the gate between them
- [The quick start in detail](docs/quick-start.md): sign-in, GitHub ingest, keeping KBL between starts, troubleshooting
- [Giving an agent its tools](docs/agents.md): `kbl-mcp`, release binaries, running agents in a loop, supervising a pool
- [The dev stack and runs](docs/dev-stack.md): Felix on its own, and creating a run
- [docs/work-tracker.md](docs/work-tracker.md): the tracker, its work kinds, grants, budgets and the dashboard
- [docs/decision-replay.md](docs/decision-replay.md): how an agent's decisions are recorded and read back
- [docs/threat-model.md](docs/threat-model.md): who can reach what, and the check behind every route and record kind
- [docs/self-hosting.md](docs/self-hosting.md): what a deployment with a real identity provider needs, and what is not built yet
- [docs/deploy.md](docs/deploy.md): the container images and the Helm chart for running KBL on Kubernetes
- [docs/ingest-setup.md](docs/ingest-setup.md): setting up ingest: a starter config, `kbl-ingest check` and its dry run
- [docs/metrics.md](docs/metrics.md): the Prometheus metrics of the tracker, ingest and `kbl-mcp`, and how to expose them
- [docs/upgrades.md](docs/upgrades.md): upgrading a running KBL and going back, and the record format rules behind it
- [docs/dashboard-research.md](docs/dashboard-research.md): the evidence behind the dashboard
- [docs/brand/story.md](docs/brand/story.md): the story of the product
- [docs/design.md](docs/design.md): the design, data model and build order
- [Felix docs](https://docs.getfelix.dev/)

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md), and [Developing](docs/developing.md) for the local checks and how CI runs them.

## License

MIT. See [LICENSE](LICENSE).
