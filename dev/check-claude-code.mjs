// Claude Code joins a run as a worker: a planner posts a task, `claude -p` starts
// kbl-mcp from dev/claude-code.mcp.json as w1, and the run's log must show w1
// claiming the task and finishing it with the right answer. This calls a model,
// so CI runs it with a scripted stand-in: --host node dev/lib/claude-standin.mjs.
//
//   cargo build -p kbl-mcp -p kbl-tool && node dev/check-claude-code.mjs
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

import { agent, check, createRunWhenReady, felixToken, giveUpAfter, killAll, runLog } from "./lib/stack.mjs";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { host: { type: "string" } },
});
// The host runs in a directory of its own, so paths given to it must be absolute.
const [command, ...hostArgs] = values.host ? [values.host, ...positionals.map((p) => resolve(p))] : ["claude"];

const TOOLS = ["task_claim", "task_complete", "task_release"].map((t) => `mcp__kbl__${t}`);
const PROMPT = `You are a worker in a run. Use the kbl tools: call task_claim, do the task it gives you,
and call task_complete with its id and your answer as the result. Do one task, then stop.`;

giveUpAfter(300, "the Claude Code check");

const token = await felixToken();
const RUN = await createRunWhenReady("claude", "Claude Code worker check");
const dir = mkdtempSync(join(tmpdir(), "claude-check-"));
let host;
try {
  const planner = await agent(token, RUN, "planner");
  const { task } = await planner.tool("task_post", {
    title: "add two numbers",
    body: "Add 4817 and 2659. The result is the number alone.",
  });
  planner.kill();

  const args = [
    ...hostArgs,
    "-p", PROMPT,
    "--mcp-config", resolve("dev/claude-code.mcp.json"),
    "--strict-mcp-config",
    "--setting-sources", "project",
    "--tools", "",
    "--allowedTools", TOOLS.join(","),
  ];
  host = spawn(command, args, {
    cwd: dir,
    env: {
      ...process.env,
      KBL_MCP: resolve(process.env.KBL_MCP ?? "target/debug/kbl-mcp"),
      KBL_RUN: RUN,
      KBL_AGENT: "w1",
      KBL_FELIX_TOKEN: token,
      KBL_FELIX_CA_FILE: resolve(process.env.KBL_FELIX_CA_FILE ?? "dev/state/broker-cert.pem"),
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const code = await new Promise((done, fail) => host.on("error", fail).on("exit", done));
  check(code === 0, `${command} exited cleanly`);

  const by = (kind) => runLog(RUN).find((r) => r.kind === kind && r.task === task && r.by === "w1");
  check(by("task_claimed"), "w1 claimed the task");
  check(by("task_done"), "w1 finished it");

  // The log holds a result by the hash of its content.
  const answer = `b-${createHash("sha256").update("7476").digest("base64url")}`;
  check(by("task_done").result === answer, "the result is the answer");
} finally {
  host?.kill("SIGKILL");
  killAll();
  rmSync(dir, { recursive: true, force: true });
}
