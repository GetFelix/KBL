// A scripted worker for supervise tests and CI, so no vendor is needed. It
// reads the MCP config the supervisor rendered for it, starts the kbl server
// that config names, completes every item work_next hands it, and exits 0
// when two waits in a row hand it nothing.
//
//   node dev/fake-worker.mjs <mcp_config_path>
//
// FAKE_WORKER_CONFIG_ROOT is the directory the supervisor renders configs
// into; a path outside it, or a symlink, is refused.
//
// FAKE_WORKER_EXIT makes it exit with that code after its first item instead,
// to stand in for a worker that fails.
//
// FAKE_WORKER_SEEN_DIR makes it write the git author and committer emails it was
// started with to a file there, so a check can see what the supervisor set.
//
// FAKE_WORKER_FINISH makes it call worker_finish once its queue is empty, as a
// hosted worker reports it is done, so the tracker logs `worker_finished`.
//
// FAKE_WORKER_HOLD makes it hold its first item until it is stopped, as a worker busy with a
// long change does, so a check can count busy workers and stop a pool that holds work.
//
// FAKE_WORKER_FOLLOW makes it act on the procedure each claim carries, as far
// as a script can: under `kbl-fix` it reports a plan with work_progress before
// completing, and an item whose title says "ambiguous" it parks with work_ask
// as kbl-escalate says. It writes what it was given (the server's instructions
// and each claim's procedure) to FAKE_WORKER_SEEN_DIR/<name>.json.
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

import { confinedConfig } from "./lib/confine.mjs";

const arg = process.argv[2];
if (!arg) {
  console.error("usage: fake-worker.mjs <mcp_config_path>");
  process.exit(2);
}
let path;
try {
  path = confinedConfig(arg, process.env.FAKE_WORKER_CONFIG_ROOT);
} catch (e) {
  console.error(`refusing the config: ${e.message}`);
  process.exit(4);
}
// The config holds the worker's token: anything but mode 600 is a bug.
const mode = statSync(path).mode & 0o777;
if (mode !== 0o600) {
  console.error(`${path} is mode ${mode.toString(8)}, not 600`);
  process.exit(3);
}
const server = JSON.parse(readFileSync(path, "utf8")).mcpServers.kbl;
const name = server.env.KBL_AGENT;
const child = spawn(server.command, server.args ?? [], {
  env: { PATH: process.env.PATH ?? "", ...server.env },
  stdio: ["pipe", "pipe", "inherit"],
});
child.stdin.on("error", () => {});
const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
const exited = new Promise((resolve) => child.on("exit", (code) => resolve(`kbl-mcp exited with ${code}`)));

let nextId = 1;
const send = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
async function call(method, params) {
  const id = nextId++;
  send({ id, method, params });
  for (;;) {
    const next = await Promise.race([lines.next(), exited.then((why) => Promise.reject(new Error(why)))]);
    if (next.done) throw new Error("kbl-mcp closed its output");
    const reply = JSON.parse(next.value);
    if (reply.id !== id) continue;
    if (reply.error) throw new Error(`${method}: ${reply.error.message}`);
    return reply.result;
  }
}
async function tool(tool, args) {
  const result = await call("tools/call", { name: tool, arguments: args });
  const text = result.content[0]?.text ?? "";
  if (result.isError) throw new Error(`${tool}: ${text}`);
  return JSON.parse(text);
}

if (process.env.FAKE_WORKER_SEEN_DIR) {
  mkdirSync(process.env.FAKE_WORKER_SEEN_DIR, { recursive: true });
  writeFileSync(
    `${process.env.FAKE_WORKER_SEEN_DIR}/${name}`,
    `${process.env.GIT_AUTHOR_EMAIL}|${process.env.GIT_COMMITTER_EMAIL}`,
  );
}

const follow = !!process.env.FAKE_WORKER_FOLLOW;
const given = { instructions: null, claims: [] };
const remember = () =>
  follow && process.env.FAKE_WORKER_SEEN_DIR && writeFileSync(`${process.env.FAKE_WORKER_SEEN_DIR}/${name}.json`, JSON.stringify(given));

try {
  const init = await call("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "fake-worker", version: "0" } });
  given.instructions = init.instructions ?? null;
  remember();
  send({ method: "notifications/initialized" });
  let empty = 0;
  while (empty < 2) {
    const reply = await tool("work_next", { wait_seconds: 3 });
    if (!reply.claimed) {
      empty++;
      continue;
    }
    empty = 0;
    given.claims.push({
      item: reply.item.id,
      procedure: reply.procedure && { name: reply.procedure.name, revision: reply.procedure.revision, text: reply.procedure.text },
      skills: (reply.skills ?? []).map((s) => s.name),
    });
    remember();
    if (process.env.FAKE_WORKER_HOLD) {
      console.error(`fake-worker ${name}: holding ${reply.item.id}`);
      await new Promise(() => {});
    }
    if (follow && /ambiguous/.test(reply.item.title ?? "")) {
      await tool("work_ask", {
        item: reply.item.id,
        question: "Should the limit apply per team or per worker?",
        options: ["per team", "per worker"],
      });
      console.error(`fake-worker ${name}: asked about ${reply.item.id}`);
      continue;
    }
    if (follow && reply.procedure?.name === "kbl-fix") {
      await tool("work_progress", { item: reply.item.id, note: "Plan: the smallest change that meets the item, with a test." });
    }
    await tool("work_complete", { item: reply.item.id });
    console.error(`fake-worker ${name}: completed ${reply.item.id}`);
    if (process.env.FAKE_WORKER_EXIT) process.exit(Number(process.env.FAKE_WORKER_EXIT));
  }
  if (process.env.FAKE_WORKER_FINISH) await tool("worker_finish", {});
  child.kill();
  process.exit(0);
} catch (error) {
  console.error(`fake-worker ${name}: ${error.message}`);
  child.kill();
  process.exit(1);
}
