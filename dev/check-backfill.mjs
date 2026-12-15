// Queue triage for existing issues against the dev stack (docs/design/kbl-builds-kbl.md, step 11; #596):
//   1. issues imported under propose wait in Triage with no children, and the preview lists them;
//   2. after the preview a person accepts one and closes another; the backfill skips both, and
//      queues the triage and augment items admit would have for the rest, ready for an agent;
//   3. a retry with the same names creates nothing, and another project's issue is never queued;
//   4. only a person's token may call either route.
//
//   cargo build -p kbl-tracker && node dev/check-backfill.mjs
import { check, giveUpAfter, killAll, personCall, personRecord, startTracker, TRACKER_URL, workLog } from "./lib/stack.mjs";

const tokens = { agents: { "tok-bfagent": "bfagent" }, people: { "tok-gab": "gab" } };
const tag = `bf${Date.now().toString(36)}`;
// Its own repository, so roots other checks left on the shared log are not in this project.
const PROJECT = { source: "github", repo: `GetFelix/${tag}` };
const ROOTS = [1, 2, 3, 4].map((n) => `${tag}-${n}`);

giveUpAfter(120, "the backfill check");

async function imported(id, n, repo) {
  await personRecord("tok-gab", { kind: "imported", item: id, source: "github", upstream_id: `${repo}#${n}`, title: `issue ${id}` });
}

const tracker = await startTracker(tokens);
try {
  for (const [i, id] of ROOTS.entries()) await imported(id, i + 1, PROJECT.repo);
  await imported(`${tag}-other`, 1, `GetFelix/${tag}-other`);

  // 1. The preview.
  const preview = await personCall("tok-gab", "/v1/work/admission/preview", { project: PROJECT });
  check(preview.waiting === 4 && preview.items.every((i) => ROOTS.includes(i.item)), `the preview lists the 4 waiting issues: ${JSON.stringify(preview)}`);

  // 2. Decisions after the preview stand.
  await personRecord("tok-gab", { kind: "accepted", item: ROOTS[0], tier: 1 });
  await personRecord("tok-gab", { kind: "closed", item: ROOTS[1] });
  const first = await personCall("tok-gab", "/v1/work/admission/backfill", { project: PROJECT, items: [...preview.items.map((i) => i.item), `${tag}-other`] });
  check(first.created.map((c) => c.item).sort().join() === [ROOTS[2], ROOTS[3]].sort().join(), `triage was queued for the two still waiting: ${JSON.stringify(first.created)}`);
  const why = Object.fromEntries(first.skipped.map((s) => [s.item, s.why]));
  check(why[ROOTS[0]] === "decided" && why[ROOTS[1]] === "closed" && why[`${tag}-other`] === "other_project", `the accepted, the closed and the other project's are skipped with why: ${JSON.stringify(first.skipped)}`);
  const proposed = () => workLog().filter((r) => r.kind === "proposed" && r.item.startsWith(tag));
  check(
    proposed().length === 4 && proposed().every((r) => r.actor === "person" && r.by === "gab" && [`${r.parent}-t`, `${r.parent}-a`].includes(r.item)),
    "each queued root got admit's two items, by the person",
  );
  check(!proposed().some((r) => r.parent === ROOTS[0]), "the accepted issue got no triage");

  // 3. A retry creates nothing.
  const again = await personCall("tok-gab", "/v1/work/admission/backfill", { project: PROJECT, items: ROOTS });
  check(again.created.length === 0 && proposed().length === 4, `a retry creates nothing: ${JSON.stringify(again)}`);
  const left = await personCall("tok-gab", "/v1/work/admission/preview", { project: PROJECT });
  check(left.waiting === 0, "nothing waits any more");

  // 4. People only.
  const agent = await fetch(`${TRACKER_URL}/v1/work/admission/backfill`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: "Bearer tok-bfagent" },
    body: JSON.stringify({ project: PROJECT, items: ROOTS }),
  });
  check(agent.status === 403, `an agent's token is refused: ${agent.status}`);

  // Leave nothing of this run ready for a later check.
  for (const id of [...ROOTS, `${tag}-other`]) await personRecord("tok-gab", { kind: "closed", item: id }).catch(() => {});
  console.log("backfill check passed");
} finally {
  killAll();
  tracker.kill();
}
