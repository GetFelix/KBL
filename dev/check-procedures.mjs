// Runs the work procedures end to end against the dev stack, with the fake profile following them
// (docs/design/kbl-builds-kbl.md, step 6):
//   1. a supervised worker gets kbl-worker and kbl-escalate as its server's instructions, and its
//      first claim carries them too;
//   2. every claim carries the procedure for the item's kind, and its `claimed` record names the
//      procedure and revision (format 33);
//   3. following it, the worker reports a plan with work_progress before it completes, and parks an
//      ambiguous item with work_ask, which spends no try;
//   4. a pool cannot take a kind it has no procedure for;
//   5. a procedure that does not load pauses the pool before any worker starts, so nothing is
//      claimed; fixed, the pool starts and the claim records the new revision.
//
// It raises the shared log to format 33, so CI runs it after the checks that need a lower format.
//
//   cargo build -p kbl-mcp -p kbl-tool -p kbl-tracker && node dev/check-procedures.mjs
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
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
  personRecord,
  raiseFormat,
  sleep,
  startTracker,
  TRACKER_URL,
  workLog,
} from "./lib/stack.mjs";

const RUN = newRunId("procedures");
const run = `proc-${Date.now()}`;
const plain = `${run}-plain`;
const ambiguous = `${run}-ambiguous`;
const later = `${run}-later`;
const tokens = { agents: { "tok-supproc": "supproc", "tok-supprocb": "supprocb" }, people: { "tok-gab": "gab" } };

giveUpAfter(240, "the procedures check");

const dir = mkdtempSync(join(tmpdir(), "procedures-"));
const broken = join(dir, "procedures");
mkdirSync(broken);
writeFileSync(join(broken, "fix.md"), "   \n");
const seenDir = join(dir, "seen");

function config(name, procedures) {
  const path = join(dir, `${name}.toml`);
  writeFileSync(
    path,
    `state_dir = ${JSON.stringify(join(dir, name))}
kbl_mcp = ${JSON.stringify(resolve(process.env.KBL_MCP ?? "target/debug/kbl-mcp"))}
default_profile = "fake"
top_up_seconds = 5
min_run_seconds = 0
share_felix_token = true
${procedures ? `procedures = ${JSON.stringify(procedures)}` : ""}

[profiles.fake]
kind = "command"
vendor = "fake"
model = "scripted"
mcp_config = "json"
pass_env = ["PATH"]
set_env = { FAKE_WORKER_CONFIG_ROOT = ${JSON.stringify(join(dir, name))}, FAKE_WORKER_FINISH = "1", FAKE_WORKER_FOLLOW = "1", FAKE_WORKER_SEEN_DIR = ${JSON.stringify(seenDir)} }
git_identity = { name = "Fake Worker", email = "fake-worker@example.test" }
command = [${JSON.stringify(process.execPath)}, ${JSON.stringify(resolve("dev/fake-worker.mjs"))}, "{mcp_config_path}"]
`,
    { mode: 0o600 },
  );
  return path;
}

async function ready(item, title, milestone) {
  await personRecord("tok-gab", { kind: "imported", item, source: "check", upstream_id: item, title, milestone });
  await personRecord("tok-gab", { kind: "accepted", item, tier: 2 });
}

const claimsOf = (item) => workLog().filter((r) => r.kind === "claimed" && r.item === item);
const revision = (text) => createHash("sha256").update(text).digest("hex").slice(0, 16);

async function until(what, done, seconds = 60) {
  for (let i = 0; i < seconds; i++) {
    if (done()) return;
    await sleep(1000);
  }
  for (const f of readdirSync(dir, { recursive: true }).filter((f) => String(f).endsWith("out.log"))) {
    console.log(`--- ${f}\n${readFileSync(join(dir, String(f)), "utf8")}`);
  }
  throw new Error(`timed out waiting for ${what}`);
}

const felix = await felixToken();
createRun(RUN, "procedures check");
const tracker = await startTracker(tokens, { KBL_CLAIM_VISIBILITY_MS: "8000", KBL_FRESH_LOG_FORMAT: "current" });
try {
  await raiseFormat("tok-gab", 33);
  const milestone = `${run}-m1`;
  await ready(plain, `item ${plain}`, milestone);
  await ready(ambiguous, `item ${ambiguous}: ambiguous limit`, milestone);

  const sup = await spawnAgent(felix, RUN, "supproc", {
    KBL_TRACKER_URL: TRACKER_URL,
    KBL_TRACKER_TOKEN: "tok-supproc",
    KBL_SUPERVISE_CONFIG: config("supproc", null),
    KBL_EXTEND_EVERY_MS: "1000",
  });
  const refused = await sup.tool("supervise_start", { count: 1, kinds: ["feature"], milestone }).then(
    () => null,
    (e) => e.message,
  );
  check(refused?.includes("no work procedure for feature"), `a pool cannot take a kind with no procedure: ${refused}`);

  await sup.tool("supervise_start", { count: 1, milestone });
  const asked = () => workLog().some((r) => r.kind === "question" && r.item === ambiguous);
  const done = () => workLog().some((r) => r.kind === "done" && r.item === plain);
  await until("the plain item done and the ambiguous one asked about", () => done() && asked());

  const seen = readdirSync(seenDir)
    .filter((f) => f.endsWith(".json"))
    .map((f) => JSON.parse(readFileSync(join(seenDir, f), "utf8")));
  const worker = seen.find((g) => g.claims.some((c) => c.item === plain));
  check(!!worker, "the worker wrote what it was given");
  check(
    worker.instructions?.includes("kbl-worker") && worker.instructions.includes("kbl-escalate") && worker.instructions.includes("work_ask"),
    "the supervised worker's server instructions are kbl-worker and kbl-escalate",
  );
  check(
    JSON.stringify(worker.claims[0].skills) === JSON.stringify(["kbl-worker", "kbl-escalate"]),
    `its first claim carries the skills: ${JSON.stringify(worker.claims[0].skills)}`,
  );
  check(
    worker.claims.every((c) => c.procedure?.name === "kbl-fix" && /^[0-9a-f]{16}$/.test(c.procedure.revision)),
    `every claim carries the fix procedure: ${JSON.stringify(worker.claims.map((c) => c.procedure?.name))}`,
  );
  check(worker.claims.slice(1).every((c) => c.skills.length === 0), "later claims do not repeat the skills");
  const builtIn = worker.claims[0].procedure.revision;
  check(revision(worker.claims[0].procedure.text) === builtIn, "the revision is the text's own hash");

  for (const item of [plain, ambiguous]) {
    const claims = claimsOf(item);
    check(
      claims.length > 0 && claims.every((r) => r.procedure?.name === "kbl-fix" && r.procedure.revision === builtIn),
      `${item}'s claim records the procedure and revision: ${JSON.stringify(claims.map((r) => r.procedure))}`,
    );
  }
  const plainLog = workLog().filter((r) => r.item === plain).map((r) => r.kind);
  check(
    plainLog.indexOf("progress") > -1 && plainLog.indexOf("progress") < plainLog.indexOf("done"),
    `the plain item had a plan reported before it was done: ${plainLog.join(", ")}`,
  );
  const ambiguousLog = workLog().filter((r) => r.item === ambiguous);
  check(!ambiguousLog.some((r) => r.kind === "done"), "the ambiguous item was not guessed at");
  check(
    !ambiguousLog.some((r) => r.kind === "released" || r.kind === "gave_up"),
    "parking it through work_ask spent no try",
  );
  const status = await sup.tool("supervise_status", {});
  check(Array.isArray(status.queue?.excluded), `status says what the pool's kinds leave out: ${JSON.stringify(status.queue)}`);
  await sup.tool("supervise_stop", { all: true });

  // A second supervisor whose own procedure for fix does not load.
  const m2 = `${run}-m2`;
  await ready(later, `item ${later}`, m2);
  const supb = await spawnAgent(felix, RUN, "supprocb", {
    KBL_TRACKER_URL: TRACKER_URL,
    KBL_TRACKER_TOKEN: "tok-supprocb",
    KBL_SUPERVISE_CONFIG: config("supprocb", broken),
    KBL_EXTEND_EVERY_MS: "1000",
  });
  // The log is shared with earlier runs, so only what this start writes counts.
  const from = workLog().length;
  const first = await supb.tool("supervise_start", { count: 1, milestone: m2 });
  check(
    first.started.length === 0 && first.note.includes("procedures did not load"),
    `nothing started with a broken procedure, and the answer says why: ${first.note}`,
  );
  const paused = await supb.tool("supervise_status", {});
  check(
    paused.top_up === "paused" && paused.paused_because?.includes("procedures did not load"),
    `the pool paused and says why: ${paused.paused_because}`,
  );
  await sleep(6000);
  check(claimsOf(later).length === 0, "nothing was claimed, so no try was spent");
  check(!workLog().slice(from).some((r) => r.kind === "worker_started" && r.by === "supprocb"), "no worker was started");

  const own = "# Our fix\n\nRequired result: a pull request, reported with work_progress.\n";
  writeFileSync(join(broken, "fix.md"), own);
  await supb.tool("supervise_start", { count: 1, milestone: m2 });
  await until("the item done under the team's own procedure", () => workLog().some((r) => r.kind === "done" && r.item === later));
  const recorded = claimsOf(later).map((r) => r.procedure);
  check(
    recorded.length > 0 && recorded.every((p) => p?.name === "kbl-fix" && p.revision === revision(own)),
    `fixed, the claim records the team's own revision: ${JSON.stringify(recorded)}`,
  );
  await supb.tool("supervise_stop", { all: true });
  console.log("procedures check passed");
} finally {
  killAll();
  tracker.kill();
}
