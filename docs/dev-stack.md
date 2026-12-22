# The dev stack and runs

The [quick start](../README.md#quick-start) runs the whole of KBL. This page covers the smaller stack the checks and
scripts use: Felix on its own, and the runs that the task tools work in.

## Running Felix locally

`dev/up.sh` starts the Felix a run needs, in containers, with nothing to install but Docker (with Compose v2) or
Podman (with a compose provider that honors `depends_on` conditions, such as podman-compose 1.4 or later) and Node 22.
Set `CONTAINER_ENGINE=docker` or `podman` to choose. Podman on macOS can only mount directories its machine shares, so
keep the checkout under your home directory.

```bash
dev/up.sh            # start from scratch and wait until it serves
node dev/check.mjs   # create a run's log, subscribe to it through the gateway, and check a run the viewer was not granted is refused
dev/down.sh          # stop it and delete its data
```

It runs Felix 0.8.0-preview.3 (a control plane and one broker, with the fleet features that store each record's publisher and allow atomic commits turned on) and
felix-gateway 0.11.0, plus a stand-in identity provider. The broker acknowledges a record only once it is written and
fsynced, which the tracker requires of `work.events`: it refuses to start on a stream a failover could cut
([What Felix must guarantee](work-tracker.md#what-felix-must-guarantee)). The stack keeps nothing between starts, so every `up.sh`
begins with a new tenant and an empty log.

Felix 0.8 keeps each stream shard in a Raft group, which forms when the stream is first used and writes entries of its own that
take offsets. The tracker's first write to a new log can therefore be refused with `work.events moved under this write; try
again`. Nothing was stored, and sending the request again works.

| What | Where |
|---|---|
| Control plane (REST) | `http://127.0.0.1:8443`, tenant `agents`, namespace `default` |
| Broker (QUIC) | `127.0.0.1:5000`, certificate written to `dev/state/broker-cert.pem` |
| Gateway (WebSocket) | `ws://127.0.0.1:8787/ws`, configured by [dev/scope.toml](../dev/scope.toml) |
| Identity provider | `http://127.0.0.1:9400`; `/token?sub=<name>&aud=kbl` mints an ID token for anyone |

A Felix principal comes from an ID token the tenant trusts, and the stand-in provider signs one for any name, so a
script can be a different agent per name. Exchange the token at the control plane
(`POST /v1/tenants/agents/token/exchange`) for a Felix token. The seed script makes `agents-admin` the tenant's
administrator: `kbl-tool` (see [Creating a run](#creating-a-run)) signs in as that name to create a run's streams and caches. The stack creates no runs itself.
The gateway's scope gives a viewer read-only access to `agents.log.<run>` and `agents.blobs.<run>` for one run at a time, and only for a run it was granted.

The stand-in provider signs in anyone, so never expose these ports beyond localhost.

## Creating a run

A run is one job: a goal, a budget and a team of agents, with its own set of Felix resources. `kbl-tool run create`
makes those resources: the run log, the tasks stream with its `workers` consumer group, the messages stream, and the
board, leases, presence, results, artifacts and spend caches (the nine in [docs/design.md](design.md#resources-per-run);
spend is a cache used as counters). It then writes `run_started` to the log with the goal, the budget and the agents.
The run's id must be new, and creating one that exists is refused.

It also creates the run's [Felix roles](design.md#grants) and assigns each to the run's own identity at `--issuer`
(by default `--idp`). `--viewer <subject>` lets a person at that issuer watch the run. Whoever runs the command needs
the right to manage the tenant's RBAC policies and assignments.

With the [dev stack](#running-felix-locally) running:

```bash
cargo run -p kbl-tool -- run create demo --goal "Review PR 12" --budget-usd 5 --workers 4
```

```text
created run demo (9 resources)
  log      agents.log.demo (run_started at offset 1)
  tasks    agents.tasks.demo (group workers)
  roles    planner, w1, w2, w3, w4, runtime, viewer, each for subject default/demo/<role> at http://127.0.0.1:9400
```

The run lists a `planner` and the workers `w1` to `w4`. `--budget-usd` is in dollars (`5` or `0.25`), and a run can
list 1 to 64 workers.

The defaults match the dev stack. Point the tool at another Felix with these, as flags or environment variables
(`kbl-tool --help` has the flag names):

| Variable | Default | What |
|---|---|---|
| `KBL_TENANT`, `KBL_NAMESPACE` | `agents`, `default` | Where the run lives |
| `KBL_FELIX_CONTROL_PLANE` | `http://127.0.0.1:8443` | Creates the resources |
| `KBL_FELIX_BROKER` | `127.0.0.1:5000` | Writes `run_started` and creates the group |
| `KBL_FELIX_CA_FILE` | `dev/state/broker-cert.pem` | The certificate the broker is trusted by, relative to where you run the tool |
| `KBL_FELIX_BROKER_NAME` | `localhost` | The name in the broker's certificate |
| `KBL_IDP` | `http://127.0.0.1:9400` | The stand-in identity provider that signs in `agents-admin` |
| `KBL_ID_TOKEN` | none | An ID token for the tenant, used instead of the stand-in provider |

The tool connects to the broker before it creates anything, so a wrong certificate path or a broker that is down fails
without using up the id. If it stops after that (the broker went away, say), the run is left without `run_started` and
the id cannot be used again, so use a new one.
