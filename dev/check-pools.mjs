// Starting agents from the dashboard against the dev stack (docs/design/kbl-builds-kbl.md, step 10):
// two supervisors, one bound to KBL and one to Felix, each a real kbl-mcp polling the tracker.
// Every request goes through the person routes the dashboard calls.
//   1. both supervisors check in, each with its project, and neither has a pool;
//   2. a request for 2 KBL workers is Requested, then acknowledged, and 2 workers hold KBL items
//      while the Felix supervisor starts nothing;
//   3. replaying the request id is refused, and no further worker starts;
//   4. a request for 1 Felix worker starts it on the Felix item, and KBL's pool is unchanged;
//   5. a request names the supervisor's own project or is refused, and an unknown supervisor is refused;
//   6. a request for 0 stops KBL's pool, and Felix's worker keeps its item;
//   7. on the log, every claim by a KBL worker is a KBL item and every Felix claim a Felix item.
//
// It raises the shared log to format 34, so CI runs it after the checks that need a lower format.
//
//   cargo build -p kbl-mcp -p kbl-tool -p kbl-tracker && node dev/check-pools.mjs
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import {
  agent as spawnAgent,
  check,
  createRun,
  felixToken,
  giveUpAfter,
  killAll,
  newRunId,
  personCall,
  personRecord,
  raiseFormat,
  sleep,
  startTracker,
  TRACKER_URL,
  workLog,
} from "./lib/stack.mjs";

const RUN = newRunId("pools");
const tag = Date.now().toString(36);
const tokens = { agents: { "tok-poolkbl": "poolkbl", "tok-poolfelix": "poolfelix" }, people: { "tok-gab": "gab" } };
const KBL = { source: "github", repo: "GetFelix/KBL" };
const FELIX = { source: "github", repo: "GetFelix/felix" };
const KBL_ITEMS = [`${tag}-k1`, `${tag}-k2`, `${tag}-k3`];
const FELIX_ITEMS = [`${tag}-f1`];

giveUpAfter(240, "the pools check");

const dir = mkdtempSync(join(tmpdir(), "pools-"));
function config(name, project) {
  const path = join(dir, `${name}.toml`);
  writeFileSync(
    path,
    `state_dir = ${JSON.stringify(join(dir, "state"))}
kbl_mcp = ${JSON.stringify(resolve(process.env.KBL_MCP ?? "target/debug/kbl-mcp"))}
default_profile = "fake"
top_up_seconds = 5
min_run_seconds = 0
share_felix_token = true

[project]
source = "${project.source}"
repo = "${project.repo}"

[profiles.fake]
kind = "command"
vendor = "fake"
model = "scripted"
mcp_config = "json"
pass_env = ["PATH"]
set_env = { FAKE_WORKER_CONFIG_ROOT = ${JSON.stringify(join(dir, "state"))}, FAKE_WORKER_HOLD = "1" }
command = [${JSON.stringify(process.execPath)}, ${JSON.stringify(resolve("dev/fake-worker.mjs"))}, "{mcp_config_path}"]
`,
    { mode: 0o600 },
  );
  return path;
}

async function pools() {
  const response = await fetch(`${TRACKER_URL}/v1/work/pools`, { headers: { authorization: "Bearer tok-gab" } });
  const body = await response.json();
  if (!response.ok) throw new Error(`pools: ${body.error ?? response.status}`);
  return Object.fromEntries(body.supervisors.map((r) => [r.supervisor, r]));
}

async function until(what, test, seconds = 60) {
  for (let i = 0; i < seconds * 2; i++) {
    const p = await pools();
    if (test(p)) return p;
    await sleep(500);
  }
  throw new Error(`waited ${seconds} s for ${what}: ${JSON.stringify(await pools())}`);
}

async function refusal(f) {
  try {
    await f();
    return null;
  } catch (e) {
    return e.message;
  }
}

const ask = (request, supervisor, count, project) =>
  personCall("tok-gab", "/v1/work/pools/request", { request, supervisor, count, ...(project ? { project } : {}) });
// Checks share the stack's log, and a rerun reuses the supervisors' names: only this run's records count.
let since = 0;
const mine = () => workLog().slice(since);
const startsBy = (sup) => mine().filter((r) => r.kind === "worker_started" && r.by === sup);
const claimsUnder = (sup) => mine().filter((r) => r.kind === "claimed" && r.sup === sup).map((r) => r.item);

async function seed(id, project) {
  await personRecord("tok-gab", { kind: "imported", item: id, source: project.source, upstream_id: `${project.repo}#${id}`, title: `pool item ${id}` });
  await personRecord("tok-gab", { kind: "accepted", item: id, tier: 2 });
}

const felix = await felixToken();
createRun(RUN, "pools check");
const tracker = await startTracker(tokens, { KBL_CLAIM_VISIBILITY_MS: "60000" });
try {
  await raiseFormat("tok-gab", 34);
  since = workLog().length;
  for (const id of KBL_ITEMS) await seed(id, KBL);
  for (const id of FELIX_ITEMS) await seed(id, FELIX);
  const env = (token, name, project) => ({
    KBL_TRACKER_URL: TRACKER_URL,
    KBL_TRACKER_TOKEN: token,
    KBL_SUPERVISE_CONFIG: config(name, project),
    KBL_EXTEND_EVERY_MS: "5000",
  });
  await spawnAgent(felix, RUN, "poolkbl", env("tok-poolkbl", "poolkbl", KBL));
  await spawnAgent(felix, RUN, "poolfelix", env("tok-poolfelix", "poolfelix", FELIX));

  // 1. Both check in with their projects.
  let p = await until("both supervisors online", (p) => p.poolkbl?.online && p.poolfelix?.online, 30);
  check(p.poolkbl.project.repo === KBL.repo && p.poolfelix.project.repo === FELIX.repo, "each supervisor checked in with its project");
  check(p.poolkbl.live === 0 && p.poolfelix.live === 0, "neither has a pool yet");

  // 2. Two KBL workers.
  const kblReq = `${tag}-kbl`;
  await ask(kblReq, "poolkbl", 2, KBL);
  check(workLog().some((r) => r.kind === "pool_requested" && r.request === kblReq && r.actor === "person" && r.count === 2), "the request is on the log, by the person");
  p = await until("the KBL supervisor's answer", (p) => p.poolkbl.request?.request === kblReq && p.poolkbl.request.ack);
  check(p.poolkbl.request.ack.applied === true, `the KBL supervisor applied it: ${JSON.stringify(p.poolkbl.request.ack)}`);
  p = await until("2 busy KBL workers", (p) => p.poolkbl.live === 2 && p.poolkbl.busy === 2);
  check(p.poolkbl.target === 2, "its target is 2");
  check(p.poolfelix.live === 0 && startsBy("poolfelix").length === 0, "the Felix supervisor started nothing");

  // 3. A replay starts nothing.
  const replay = await refusal(() => ask(kblReq, "poolkbl", 2, KBL));
  check(replay?.includes("duplicate"), `replaying the request id is refused: ${replay}`);
  await sleep(6000);
  check(startsBy("poolkbl").length === 2, `no further KBL worker started: ${startsBy("poolkbl").length}`);
  const acks = mine().filter((r) => r.kind === "pool_acknowledged" && r.request === kblReq);
  check(acks.length === 1 && acks[0].by === "poolkbl", "the request was answered once, by its supervisor");

  // 4. One Felix worker, and KBL's pool is unchanged.
  const felixReq = `${tag}-felix`;
  await ask(felixReq, "poolfelix", 1);
  p = await until("1 busy Felix worker", (p) => p.poolfelix.request?.ack?.applied && p.poolfelix.live === 1 && p.poolfelix.busy === 1);
  check(p.poolkbl.live === 2 && p.poolkbl.busy === 2 && startsBy("poolkbl").length === 2, "KBL's pool is unchanged");

  // 5. A request never points a pool at another project.
  const wrong = await refusal(() => ask(`${tag}-wrong`, "poolfelix", 2, KBL));
  check(wrong?.includes("wrong_project"), `asking the Felix supervisor for KBL work is refused: ${wrong}`);
  const unknown = await refusal(() => ask(`${tag}-nobody`, "nobody", 1));
  check(unknown?.includes("unknown_supervisor"), `an unknown supervisor is refused: ${unknown}`);
  const notPerson = await fetch(`${TRACKER_URL}/v1/work/pools/request`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: "Bearer tok-poolkbl" },
    body: JSON.stringify({ request: `${tag}-agent`, supervisor: "poolkbl", count: 1 }),
  });
  check(notPerson.status === 403, `an agent's token cannot make a request: ${notPerson.status}`);

  // 6. Stopping KBL's pool leaves Felix's.
  const stopReq = `${tag}-kbl-stop`;
  await ask(stopReq, "poolkbl", 0, KBL);
  p = await until("KBL's pool stopped", (p) => p.poolkbl.request?.request === stopReq && p.poolkbl.request.ack?.applied && p.poolkbl.live === 0);
  const kblWorkers = startsBy("poolkbl").map((r) => r.worker);
  check(
    kblWorkers.every((w) => mine().some((r) => r.kind === "worker_stopped" && r.worker === w)),
    "both KBL workers were stopped",
  );
  check(p.poolfelix.live === 1 && p.poolfelix.busy === 1, "Felix's worker keeps its item");

  // 7. The log agrees. A KBL worker may take any ready KBL item on the shared log, not only this run's.
  const repoOf = new Map(workLog().filter((r) => r.kind === "imported").map((r) => [r.item, String(r.upstream_id).split("#")[0].toLowerCase()]));
  const kblClaims = claimsUnder("poolkbl");
  const felixClaims = claimsUnder("poolfelix");
  check(kblClaims.length >= 2 && kblClaims.every((i) => repoOf.get(i) === "getfelix/kbl"), `every KBL worker claim is a KBL item: ${kblClaims}`);
  check(felixClaims.length >= 1 && felixClaims.every((i) => repoOf.get(i) === "getfelix/felix"), `every Felix worker claim is a Felix item: ${felixClaims}`);

  // Leave nothing of this run running or ready for a later check.
  await ask(`${tag}-felix-stop`, "poolfelix", 0);
  await until("Felix's pool stopped", (p) => p.poolfelix.request?.ack && p.poolfelix.live === 0);
  for (const id of new Set([...KBL_ITEMS, ...FELIX_ITEMS, ...kblClaims, ...felixClaims])) {
    await personRecord("tok-gab", { kind: "closed", item: id }).catch(() => {});
  }
  console.log("pools check passed");
} finally {
  killAll();
  tracker.kill();
}
