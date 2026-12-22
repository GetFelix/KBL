// A stand-in for `claude -p` in dev/check-claude-code.mjs, with no model behind
// it: it starts kbl-mcp from the --mcp-config file, expanding ${VAR} and
// ${VAR:-default} as Claude Code does, and works one task.
import { readFileSync } from "node:fs";
import { agent } from "./stack.mjs";

const config = JSON.parse(readFileSync(process.argv[process.argv.indexOf("--mcp-config") + 1], "utf8"));
const expand = (text) =>
  text.replace(/\$\{(\w+)(?::-([^}]*))?\}/g, (_, name, fallback) => {
    const value = process.env[name] ?? fallback;
    if (value === undefined) throw new Error(`the config needs ${name}`);
    return value;
  });
const { command, env } = config.mcpServers.kbl;
const set = Object.fromEntries(Object.entries(env).map(([name, value]) => [name, expand(value)]));
const session = await agent(set.KBL_FELIX_TOKEN, set.KBL_RUN, set.KBL_AGENT, set, expand(command));

const claim = await session.tool("task_claim", { wait_seconds: 10 });
if (!claim.claimed) throw new Error("there was no task to claim");
const sum = claim.task.body.match(/\d+/g).reduce((total, n) => total + Number(n), 0);
await session.tool("task_complete", { task: claim.task.id, result: String(sum) });
session.kill();
