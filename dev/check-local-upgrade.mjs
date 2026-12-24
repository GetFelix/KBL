#!/usr/bin/env node
// The upgrade drill for a durable installation (dev/local.sh; design:
// docs/design/kbl-builds-kbl.md, step 12). On the restart drill's kind of log it
// leaves one finished item, one held item and one ready item, then:
//   - upgrades with dev/local.sh upgrade, and checks that every item is still
//     there at the same stage, the holder resumes its item, the history names the
//     build before with its log format, and the backup it took exists;
//   - raises the log to the format the new build writes, and checks that
//     dev/local.sh rollback refuses, changing nothing: same pins, same items,
//     the log not moved. If the new build writes no newer format, it checks
//     instead that rollback goes back to the old pins and loses nothing.
//
//   dev/local.sh init --name drill --build      (in a checkout of the build to start from)
//   KBL_TOOL=target/debug/kbl-tool node dev/check-local-upgrade.mjs --name drill --build --hand-off
//
// --to vX.Y.Z or --build picks the new build; --hand-off goes on with the held
// item still held (needed when the running build cannot pause claims). When the
// new build writes a newer format, the log is raised and rollback must refuse;
// when it does not, rollback must go back and lose nothing.
// Run it once, on a fresh installation of its own: it needs a log with no other
// ready work, and the fixes it finishes stay in review.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (flag) => {
  const at = process.argv.indexOf(flag);
  return at > 0 ? process.argv[at + 1] : undefined;
};
const name = arg("--name") ?? "default";
const to = arg("--to");
const build = process.argv.includes("--build");
const handOff = process.argv.includes("--hand-off");
if (!to === !build) {
  console.error("give one of --to vX.Y.Z or --build");
  process.exit(2);
}
const home = process.env.KBL_LOCAL_HOME ?? join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local/share"), "kbl");
const dir = join(home, name);
const stack = join(dir, "stack");
const TRACKER = "http://127.0.0.1:8790";

const tokens = JSON.parse(readFileSync(join(stack, "state", "tracker-tokens.json"), "utf8"));
const person = Object.keys(tokens.people)[0];
const agentToken = Object.fromEntries(Object.entries(tokens.agents).map(([token, agent]) => [agent, token]));

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failed++;
}

// A connection kept from before the tracker restarted is closed under the call,
// so a failed connection is tried again for half a minute.
async function call(token, path, body) {
  let response;
  for (let tries = 0; ; tries++) {
    try {
      response = await fetch(`${TRACKER}${path}`, {
        method: body === undefined ? "GET" : "POST",
        headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      break;
    } catch (e) {
      if (tries >= 30) throw e;
      await new Promise((r) => setTimeout(r, 1000));
    }
  }
  const reply = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${path}: ${reply.why ?? reply.error ?? response.status}`);
  return reply;
}
const record = (record) => call(person, "/v1/work/records", { record });
const as = (agent) => (path, body) => call(agentToken[agent], path, body);

async function takeNext(agent, seconds) {
  const until = Date.now() + seconds * 1000;
  for (;;) {
    const reply = await as(agent)("/v1/work/next", { wait_seconds: 3 }).catch((e) => ({ claimed: false, error: e.message }));
    if (reply.claimed || Date.now() > until) return reply;
  }
}

// This run's items, id to stage and holder.
async function items() {
  const reply = await call(person, "/v1/work/items");
  return Object.fromEntries(
    reply.items.filter((i) => i.item.startsWith(run)).map((i) => [i.item, `${i.stage}${i.held_by ? ` by ${i.held_by}` : ""}`]),
  );
}
async function formats() {
  const me = await call(person, "/v1/me");
  return { log: Math.max(...me.teams.map((t) => t.log_format ?? 0)), writes: me.current_format };
}
const env = () => readFileSync(join(stack, ".env"), "utf8");
const history = () => readFileSync(join(dir, "history.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));

function local(args) {
  const out = spawnSync(join(here, "local.sh"), [...args, "--name", name], { encoding: "utf8" });
  const said = `${out.stdout}${out.stderr}`.trimEnd();
  if (said) console.log(said.replace(/^/gm, "  | "));
  return { ok: out.status === 0, err: out.stderr };
}

const run = `upgrade-${Date.now().toString(36)}`;
async function seed(item) {
  await record({ kind: "imported", item, source: "upgrade-drill", upstream_id: item, title: `upgrade drill ${item}` });
  await record({ kind: "accepted", item, tier: 1 });
}

// A finished fix waits in review, and the review limit holds back new fixes:
// an earlier run's items would keep this run's from being handed out.
const earlier = (await call(person, "/v1/work/items")).items.filter((i) => i.item.startsWith("upgrade-") && i.stage === "in_review");
if (earlier.length) {
  console.error(`${earlier.length} item(s) of an earlier drill wait in review here; run the drill on a fresh installation`);
  process.exit(1);
}

// 1. One finished, one held, one ready.
const [done, held, ready] = ["done", "held", "ready"].map((s) => `${run}-${s}`);
await seed(done);
const first = await takeNext("agent1", 30);
check(first.claimed && first.item.id === done, `agent1 takes ${done}`);
await as("agent1")("/v1/work/complete", { item: done });
await seed(held);
const second = await takeNext("agent2", 30);
check(second.claimed && second.item.id === held, `agent2 holds ${held}`);
await seed(ready);
const before = await items();
const old = await formats();
const oldPins = env();
console.log(`before: format ${old.log} (the running build writes ${old.writes}), ${JSON.stringify(before)}`);

// 2. Upgrade. The holder keeps extending, as a working agent does.
const keep = setInterval(() => as("agent2")("/v1/work/extend", { item: held }).catch(() => {}), 10_000);
const up = local(["upgrade", ...(build ? ["--build"] : ["--tag", to]), ...(handOff ? ["--hand-off"] : []), "--drain", "20"]);
clearInterval(keep);
check(up.ok, "dev/local.sh upgrade succeeds");
if (!up.ok) process.exit(1);
const after = await items();
check(JSON.stringify(after) === JSON.stringify(before), `every item is there at the same stage after the upgrade: ${JSON.stringify(after)}`);
const resumed = await takeNext("agent2", 30);
check(resumed.claimed && resumed.item.id === held, `agent2 resumes ${held} on the new build`);
const lines = history();
const ran = lines.findLast((l) => l.event === "running");
const upgraded = lines.at(-1);
check(ran?.log_format === old.log && ran?.writes_format === old.writes, "the history records the build before with its log format");
check(upgraded?.event === "upgraded" && existsSync(upgraded.backup ?? ""), `the backup it took exists: ${upgraded?.backup}`);
const now = await formats();
if (now.writes > old.writes) {
  // 3. Raise the log past what the old build reads; rollback must refuse.
  await record({ kind: "format_raised", to: now.writes });
  const raised = await formats();
  check(raised.log === now.writes, `the log is raised to format ${now.writes}`);
  const pins = env();
  const atBefore = (await call(person, "/v1/work/items")).at;
  const back = local(["rollback"]);
  check(!back.ok && back.err.includes("refused"), "dev/local.sh rollback refuses");
  check(env() === pins && pins !== oldPins, "the pins are unchanged by the refused rollback");
  check((await call(person, "/v1/work/items")).at === atBefore, "the refused rollback wrote nothing to the log");
} else {
  // 3. The new build writes no newer format, so the old one reads the log: rollback goes back.
  console.log(`the new build writes format ${now.writes} too, so rollback is allowed here`);
  const back = local(["rollback", ...(handOff ? ["--hand-off"] : []), "--drain", "20"]);
  check(back.ok, "dev/local.sh rollback goes back to the build before");
  check(env() === oldPins, "the pins are the old build's again");
  check(history().at(-1)?.event === "rolled_back", "the history records the rollback");
  const again = await takeNext("agent2", 30);
  check(again.claimed && again.item.id === held, `agent2 resumes ${held} after the rollback`);
}
check(JSON.stringify(await items()) === JSON.stringify(before), "every item is still there at the same stage");

// 4. The work goes on: the held item and the ready one are finished on the new build.
await as("agent2")("/v1/work/complete", { item: held });
const last = await takeNext("agent3", 30);
check(last.claimed && last.item.id === ready, `agent3 takes ${ready}`);
await as("agent3")("/v1/work/complete", { item: ready });
const end = await items();
// A finished item waits for its review, or is done if none is asked.
check(Object.values(end).every((s) => s === "in_review" || s === "done"), `every item finished: ${JSON.stringify(end)}`);

if (failed) {
  console.error(`${failed} check(s) failed`);
  process.exit(1);
}
console.log("upgrade drill ok");
