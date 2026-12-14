#!/usr/bin/env node
// The restart drill for a durable installation (dev/local.sh; design:
// docs/design/kbl-builds-kbl.md, section 6). Against a running installation it
// leaves one unanswered question, one held item and one pending proposal,
// restarts the whole stack with dev/local.sh stop and start, and checks that:
//   - the tracker replays at least as far as the log reached before the stop;
//   - the question is still open and is answered once, and the asked item is then
//     claimed and completed by a replacement agent;
//   - the held item has exactly one holder: its first holder resumes it, or it
//     comes free once and one other agent claims it;
//   - the proposal is still pending and a person can accept it.
//
//   dev/local.sh init --name drill && node dev/check-restart.mjs --name drill
//
// Run it on an installation of its own: it needs a log with no other ready work,
// and it completes the items it makes. Its items are named restart-<time>-*.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const nameAt = process.argv.indexOf("--name");
const name = nameAt > 0 ? process.argv[nameAt + 1] : "default";
const home = process.env.KBL_LOCAL_HOME ?? join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local/share"), "kbl");
const stack = join(home, name, "stack");
const TRACKER = "http://127.0.0.1:8790";
const METRICS = "http://127.0.0.1:9790/metrics";

const tokens = JSON.parse(readFileSync(join(stack, "state", "tracker-tokens.json"), "utf8"));
const person = Object.keys(tokens.people)[0];
const agentToken = Object.fromEntries(Object.entries(tokens.agents).map(([token, agent]) => [agent, token]));

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failed++;
}

async function call(token, path, body) {
  const response = await fetch(`${TRACKER}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
  });
  const reply = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${path}: ${reply.why ?? reply.error ?? response.status}`);
  return reply;
}
const record = (record) => call(person, "/v1/work/records", { record });
const as = (agent) => (path, body) => call(agentToken[agent], path, body);

async function refusal(f) {
  try {
    await f();
    return null;
  } catch (e) {
    return e.message;
  }
}

// Claims until the agent is handed something or the time is up.
async function takeNext(agent, seconds) {
  const until = Date.now() + seconds * 1000;
  for (;;) {
    const reply = await as(agent)("/v1/work/next", { wait_seconds: 3 }).catch((e) => ({ claimed: false, error: e.message }));
    if (reply.claimed || Date.now() > until) return reply;
  }
}

// Claims, and checks it was handed `want`. The drill releases nothing, because a
// release spends one of the item's tries; it needs a log with no other ready work.
async function takeItem(agent, want, seconds) {
  const got = await takeNext(agent, seconds);
  if (got.claimed && got.item.id !== want) {
    console.error(`${agent} was handed ${got.item.id}, not ${want}: run the drill on its own installation`);
    process.exit(1);
  }
  return got;
}

async function gauge(series) {
  const text = await (await fetch(METRICS)).text();
  const line = text.split("\n").find((l) => l.startsWith(series));
  return line ? Number(line.trim().split(/\s+/).pop()) : null;
}

function local(command) {
  const run = spawnSync(join(here, "local.sh"), [command, "--name", name], { stdio: "inherit" });
  if (run.status !== 0) throw new Error(`dev/local.sh ${command} failed`);
}

const run = `restart-${Date.now().toString(36)}`;
const asked = `${run}-asked`;
const held = `${run}-held`;
async function seed(item) {
  await record({ kind: "imported", item, source: "restart-drill", upstream_id: item, title: `restart drill ${item}` });
  await record({ kind: "accepted", item, tier: 1 });
}

// Before: a question, a hold and a proposal.
await seed(asked);
const a = await takeItem("agent1", asked, 60);
check(a.claimed && a.item.id === asked, `agent1 claimed ${asked}`);
const proposal = await as("agent1")("/v1/work/post", { item: asked, key: "found", work: "proposal", title: "found during the drill" });
check(proposal.created, `agent1 posted proposal ${proposal.item}`);
const question = await as("agent1")("/v1/work/ask", { item: asked, text: { text: "Which side should win after a restart?" }, options: ["log", "memory"] });
check(typeof question.offset === "number", `agent1 asked a question at offset ${question.offset}`);

await seed(held);
const h = await takeItem("agent2", held, 60);
check(h.claimed && h.item.id === held, `agent2 holds ${held} (attempt ${h.attempt})`);

// The tip is read every few seconds: wait until it covers the last write.
let tipBefore = null;
for (let i = 0; i < 30 && !(tipBefore >= question.offset + 1); i++) {
  await new Promise((r) => setTimeout(r, 1000));
  tipBefore = await gauge("kbl_tracker_stream_tip_offset");
}
console.log(`log tip before the restart: ${tipBefore}`);

local("stop");
local("start");

// After.
const applied = await gauge("kbl_tracker_fold_applied_offset");
check(applied !== null && tipBefore !== null && applied >= tipBefore - 1, `the tracker replayed to ${applied} (tip was ${tipBefore})`);

// The held item first, while nothing else is ready: its holder resumes it, or it comes free once.
const resumed = await takeNext("agent2", 10);
let holder = null;
if (resumed.claimed && resumed.item.id === held) {
  holder = "agent2";
  console.log(`agent2 resumed ${held} at attempt ${resumed.attempt}`);
} else {
  console.log(`agent2 did not resume ${held}: ${resumed.note ?? resumed.error ?? "nothing handed over"}`);
}
const other = await takeItem("agent3", held, holder ? 5 : 600);
if (holder) {
  check(!other.claimed, `${held} has one holder: agent3 was handed nothing while agent2 holds it`);
} else {
  check(other.claimed, `${held} came free once and agent3 claimed it`);
  holder = other.claimed ? "agent3" : null;
}
if (holder) {
  const done = await refusal(() => as(holder)("/v1/work/complete", { item: held }));
  check(done === null, `${holder} completed ${held}${done ? `: ${done}` : ""}`);
}

const pending = await takeNext("agent5", 3);
check(!pending.claimed, "the proposal is not claimable before a person accepts it");
const accepted = await refusal(() => call(person, "/v1/work/proposals/accept", { item: proposal.item }));
check(accepted === null, `the proposal is still pending and a person accepted it${accepted ? `: ${accepted}` : ""}`);
const p = await takeItem("agent5", proposal.item, 30);
check(p.claimed, `agent5 claimed the accepted proposal ${proposal.item}`);
if (p.claimed) await as("agent5")("/v1/work/complete", { item: proposal.item });

const answered = await refusal(() => call(person, "/v1/work/questions/answer", { item: asked, chosen: "log" }));
check(answered === null, `the question is still open and was answered${answered ? `: ${answered}` : ""}`);
const twice = await refusal(() => call(person, "/v1/work/questions/answer", { item: asked, chosen: "memory" }));
check(twice !== null, "a second answer is refused");

// The answered item goes back to work, for a replacement agent.
const back = await takeItem("agent4", asked, 30);
check(back.claimed, `a replacement agent claimed ${asked} after the answer`);
if (back.claimed) {
  const context = await as("agent4")("/v1/work/context", { item: asked });
  const answer = (context.context ?? []).find((e) => e.entry === "answer");
  check(answer !== undefined, "the replacement agent reads the answer in the item's context");
  const done = await refusal(() => as("agent4")("/v1/work/complete", { item: asked }));
  check(done === null, `agent4 completed ${asked}${done ? `: ${done}` : ""}`);
}

console.log(failed ? `${failed} check(s) failed` : "the restart drill passed");
process.exit(failed ? 1 : 0);
