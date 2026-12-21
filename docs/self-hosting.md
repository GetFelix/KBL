# Self-hosting with a real identity provider

The [quick start](quick-start.md) is a local trial: its identity provider signs in anyone, the tracker speaks plain
HTTP and nothing keeps its data. This page is the scope of a real deployment: what you set up, what works today and
what does not yet ([issue 316](https://github.com/GetFelix/KBL/issues/316)). The commands for Kubernetes are in
[deploy.md](deploy.md).

## Where it stands

| Need | State |
| --- | --- |
| People sign in through your identity provider | Works: Entra ID, Keycloak, another OIDC provider or GitHub ([sign-in](design/sign-in.md)). Each person is also listed in the token file, and you grant them the viewer role in Felix by hand |
| TLS in front of the tracker and dashboard | Works: terminate it at the Ingress or your own proxy |
| Felix state that survives restarts | Yours to set up, with Felix's chart (below) |
| Tracker state that survives restarts | Works: the tracker keeps none that cannot be rebuilt from Felix |
| The tracker's own identity from your provider | **Partly.** It takes a ready ID token and cannot renew it (below) |
| An identity per agent | **Partly.** `kbl-mcp` can renew from any ID token you supply; KBL does not make the Felix grants |

So a deployment can run today if your provider will issue the tracker an ID token that lasts as long as you are
willing to go between restarts. If it will not, wait for the first gap below.

## Set up

1. **Felix.** Install it from its own chart. Give the brokers and the control plane persistent volumes: the work log
   is the only copy of KBL's state. Set `FELIX_ACK_ON_COMMIT=true` and `FELIX_DURABLE_FSYNC_MODE=on_commit`, or create
   `work.events` with `Quorum` ([why](work-tracker.md#what-felix-must-guarantee)). Do not carry over the quick start's
   bootstrap token or `FELIX_CONTROLPLANE_OIDC_ALLOW_INSECURE_HTTP`.
2. **The tenant's issuers.** The Felix tenant's `idp_issuers` needs one entry for each issuer whose tokens reach the
   control plane: your provider (for the tracker, `kbl-tool` and any agent it signs in) and the tracker itself (for
   people in the dashboard, [the entry](design/sign-in.md#registering-the-issuer-with-felix)). Each entry's
   `audiences` must match the `aud` of the tokens that issuer sends.
3. **Principals and grants.** Felix names a principal `sha256(issuer|subject)`, in hex:

   ```bash
   printf '%s' 'https://kbl.example.com|person:ana' | sha256sum
   ```

   | Who | Principal is made from | Grant |
   | --- | --- | --- |
   | The tracker | Your provider's issuer and the token's `sub` | Tenant admin, which is what the dev stack uses. A narrower role has not been written or tested |
   | A person in the dashboard | `public_url` and `person:<name in the token file>` | `stream.subscribe` on `stream:<tenant>/<namespace>/work.events` |
   | The brokers | Felix's own setup | Felix's chart |
   | An agent | The issuer of its ID token and its `sub` | What its run needs ([resources per run](design.md#resources-per-run)) |

   [dev/seed.mjs](../dev/seed.mjs) does all of this for the stand-in provider and is the worked example.
4. **The tracker and dashboard.** Follow [deploy.md](deploy.md): the token file, the sign-in Secret, the CA and TLS.
   Set `allow_token_paste` to `false`, and give the token file's people long random tokens or none: a person token
   there works on every route, whatever that setting says.
5. **Agents.** Give each session its own tracker token ([one per session](work-tracker.md#one-agent-token-per-session))
   and its own Felix ID token through `KBL_FELIX_ID_TOKEN_FILE` or `KBL_FELIX_ID_TOKEN_COMMAND`
   ([giving an agent its tools](agents.md)). The ID token can come from your provider, or from the tracker's
   `POST /v1/auth/agent-token` if `sign-in.json` sets
   [`agent_audience`](design/sign-in.md#agent-id-tokens) and the tracker's issuer entry lists it.

## What persists, and what to keep safe

| What | Where | If lost |
| --- | --- | --- |
| The work log and, with teams, the org log | Felix's brokers | Everything. [Back them up](backup-restore.md) |
| Tenant, grants and resources | Felix's control plane | Set them up again. The backup does not hold them |
| Token file, signing key, client secrets | Your Secrets | Recreate them. A new signing key signs everyone out |
| Fold snapshots | The tracker's disk (an `emptyDir` in the chart) | A slower start |

## Not built yet

- **The tracker cannot renew its Felix identity from a real provider.** `KBL_IDP` (the chart's `felix.idp`) calls
  `GET /token?sub=agents-admin&aud=kbl`, which only the stand-in provider answers: it is not an OIDC endpoint. Use
  `KBL_ID_TOKEN` (`felix.idTokenSecret`), which is read once at start. After it expires, the tracker's next connection
  to Felix fails until you put a new token in the Secret and restart it. `kbl-tool` has the same limit, which matters
  less for a command you run once. Reading the token from a file, as `kbl-mcp` does, would close this.
- **Agent identities are not wired up.** `kbl-mcp` does not ask the tracker for its ID token by itself, and
  `kbl-tool run` does not grant a run's roles to agent principals
  ([the next steps](design/sign-in.md#agent-id-tokens), issues [40](https://github.com/GetFelix/KBL/issues/40) and
  [28](https://github.com/GetFelix/KBL/issues/28)).
- **Adding a person does not grant them in Felix.** You add the viewer grant yourself.
- **felix-gateway is not in the chart.** You run it, with TLS
  ([the dashboard and its gateway](deploy.md#the-dashboard-and-its-gateway)).
- **One tracker only** ([issue 124](https://github.com/GetFelix/KBL/issues/124)).
