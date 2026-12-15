// Workers bound to a project against the dev stack (docs/design/kbl-builds-kbl.md, step 5):
// a KBL supervisor's worker and a Felix supervisor's worker share one log and one tracker.
//   1. Felix has the most urgent item: the KBL worker takes KBL's, then has nothing to do,
//      and the Felix item stays unclaimed;
//   2. the KBL worker cannot reach Felix by naming its repo, by peek or by claim;
//   3. the tracker restarts while the KBL worker holds an item: the worker resumes it and
//      still cannot take the Felix item;
//   4. the KBL pool stops: the item it held goes back, to KBL's queue, and the Felix worker
//      takes only Felix's item; a replacement KBL worker takes the KBL item;
//   5. on the log, every claim by a KBL worker is a KBL item and every Felix claim a Felix item.
// Each fix completes only with its pull request in the worker's project (step 7): the first try
// without one is refused with a reason and the refusal is on the log, once.
//
// It raises the shared log to format 32, so CI runs it after the checks that need a lower format.
//
//   cargo build -p kbl-tracker && node dev/check-bound-workers.mjs
import { check, giveUpAfter, killAll, personRecord, raiseFormat, startTracker, TRACKER_URL, workLog } from "./lib/stack.mjs";

const tokens = {
  agents: { "tok-supkbl": "supkbl", "tok-supfelix": "supfelix" },
  people: { "tok-gab": "gab" },
};
// Checks share the stack's log, so this run's items have names of their own.
const run = `b${Date.now().toString(36)}`;
const KBL = { source: "github", repo: "GetFelix/KBL" };
// A pull request belongs to one item, so each run names its own numbers.
const prBase = Date.now() % 1_000_000_000;
const FELIX = { source: "github", repo: "GetFelix/felix" };

giveUpAfter(180, "the bound workers check");

async function call(token, path, body) {
  const response = await fetch(`${TRACKER_URL}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
  });
  const reply = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${path}: ${reply.why ?? reply.error ?? response.status}`);
  return reply;
}

async function refusal(f) {
  try {
    await f();
    return null;
  } catch (e) {
    return e.message;
  }
}

async function seed(id, repo, tier) {
  await personRecord("tok-gab", { kind: "imported", item: id, source: "github", upstream_id: `${repo}#${id}`, title: `item ${id}` });
  await personRecord("tok-gab", { kind: "accepted", item: id, tier });
}

const next = (token, body = {}) => call(token, "/v1/work/next", { wait_seconds: 2, ...body });
const claimsBy = (worker) => workLog().filter((r) => r.kind === "claimed" && r.by === worker).map((r) => r.item);

let tracker = await startTracker(tokens);
try {
  await raiseFormat("tok-gab", 32);
  const kblWorker = `supkbl-${run}`;
  const felixWorker = `supfelix-${run}`;
  const k = await call("tok-supkbl", "/v1/work/workers", { worker: kblWorker, project: KBL });
  const f = await call("tok-supfelix", "/v1/work/workers", { worker: felixWorker, project: FELIX });
  check(k.token && f.token, "each supervisor started a worker bound to its project");
  const started = workLog().filter((r) => r.kind === "worker_started" && [kblWorker, felixWorker].includes(r.worker));
  check(
    started.length === 2 && started.every((r) => r.v >= 32 && r.project),
    "both worker_started records carry their project at format 32",
  );

  // 1. Felix's item is the most urgent; KBL's worker takes KBL's.
  const felix1 = `${run}-felix1`;
  const kbl1 = `${run}-kbl1`;
  await seed(felix1, FELIX.repo, 0);
  await seed(kbl1, "getfelix/kbl", 3);
  const first = await next(k.token);
  check(first.claimed && first.item.id === kbl1, `the KBL worker took ${kbl1}, not the tier 0 Felix item`);
  const noEvidence = await refusal(() => call(k.token, "/v1/work/complete", { item: kbl1 }));
  check(noEvidence?.includes("no_evidence"), `a fix with no pull request is not completed: ${noEvidence}`);
  await refusal(() => call(k.token, "/v1/work/complete", { item: kbl1 }));
  const logged = workLog().filter((r) => r.kind === "refused" && r.item === kbl1 && r.op === "complete");
  check(logged.length === 1 && logged[0].actor === "tracker", `the refusal is on the log, once: ${logged.length}`);
  await call(k.token, "/v1/work/progress", { item: kbl1, note: { text: "opened the fix" }, pr: `${KBL.repo}#${prBase}` });
  await call(k.token, "/v1/work/complete", { item: kbl1 });
  check(workLog().some((r) => r.kind === "done" && r.item === kbl1), "with its pull request recorded it completes");
  const empty = await next(k.token);
  check(!empty.claimed, "with KBL's queue drained the KBL worker is handed nothing");

  // 2. No way around the binding.
  const moved = await refusal(() => next(k.token, { repo: FELIX.repo }));
  check(moved?.includes("outside_project"), `naming Felix's repo is refused: ${moved}`);
  const peek = await call(k.token, "/v1/work/peek", {});
  check(peek.next.length === 0, "the KBL worker's peek lists nothing of Felix's");

  // 3. A restart while the KBL worker holds an item.
  const kbl2 = `${run}-kbl2`;
  await seed(kbl2, KBL.repo, 2);
  const held = await next(k.token);
  check(held.claimed && held.item.id === kbl2, `the KBL worker holds ${kbl2}`);
  tracker.kill();
  tracker = await startTracker(tokens);
  const resumed = await next(k.token);
  check(resumed.claimed && resumed.item.id === kbl2, `after the restart the KBL worker resumes ${kbl2}`);
  check(!claimsBy(kblWorker).includes(felix1), "and it never claimed the Felix item");

  // 4. The KBL pool stops while holding kbl2.
  await call("tok-supkbl", "/v1/work/workers/stop", { worker: kblWorker });
  const felixTook = await next(f.token);
  check(felixTook.claimed && felixTook.item.id === felix1, `the Felix worker took ${felix1}`);
  await call(f.token, "/v1/work/progress", { item: felix1, note: { text: "opened the fix" }, pr: `${FELIX.repo}#${prBase + 1}` });
  await call(f.token, "/v1/work/complete", { item: felix1 });
  const felixAgain = await next(f.token);
  check(!felixAgain.claimed, `the Felix worker is not handed ${kbl2}, which went back to KBL's queue`);

  // A replacement KBL worker picks kbl2 up, which also leaves the shared log with no
  // ready item of this run for a later check.
  const replacement = `supkbl-${run}r`;
  const r = await call("tok-supkbl", "/v1/work/workers", { worker: replacement, project: KBL });
  const picked = await next(r.token);
  check(picked.claimed && picked.item.id === kbl2, `a replacement KBL worker took ${kbl2}`);
  await call(r.token, "/v1/work/progress", { item: kbl2, note: { text: "opened the fix" }, pr: `${KBL.repo}#${prBase + 2}` });
  await call(r.token, "/v1/work/complete", { item: kbl2 });

  // 5. The log agrees.
  const kblItems = new Set([kbl1, kbl2]);
  check(claimsBy(replacement).every((i) => kblItems.has(i)), `every replacement claim is a KBL item: ${claimsBy(replacement)}`);
  check(claimsBy(kblWorker).every((i) => kblItems.has(i)), `every KBL worker claim is a KBL item: ${claimsBy(kblWorker)}`);
  check(claimsBy(felixWorker).every((i) => i === felix1), `every Felix worker claim is a Felix item: ${claimsBy(felixWorker)}`);
} finally {
  killAll();
}
