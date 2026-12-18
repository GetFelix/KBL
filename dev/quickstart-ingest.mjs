#!/usr/bin/env node
// Sets up the quick start's ingest container (dev/up.sh runs this). It follows
// the repositories in KBL_INGEST_REPOS (OWNER/NAME, comma-separated) and imports
// every open issue of each, to wait in Triage for a person (mode propose). Two
// variables narrow that: KBL_INGEST_LABELS takes only issues carrying every label
// listed (default empty: no label filter), and KBL_INGEST_MODE=admit also queues
// triage for agents at once (default propose). A rule holds at most 500 open issues;
// KBL_INGEST_CAP raises it. The GitHub token is $GITHUB_TOKEN,
// else `gh auth token`.
//
// With both, it writes into dev/state: github-token and ingest-tracker.token
// (ingest's tracker token), mode 600, and ingest-quickstart.json (the config, which names
// the token files). Without either, it writes none of them and the container
// exits at once, saying so (dev/ingest-entrypoint.sh). The token is never printed.
//
//   node dev/quickstart-ingest.mjs            write the files, print what ingest will do
//   node dev/quickstart-ingest.mjs --summary  print it again from the files written
//   node dev/quickstart-ingest.mjs --seed     add those repositories as sources through the tracker
//
// The worker is tracker-managed: its file names a group and no rules, so the
// repositories are sources the tracker holds, and Settings > Sources can list,
// add, pause and remove them. A worker with rules in its file would instead
// keep the team's sources closed to the dashboard (config_conflict).
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { buildRules, hostGithubToken, ingestConfig, ingestTrackerToken } from "./lib/ingest-rule.mjs";

const state = join(dirname(fileURLToPath(import.meta.url)), "state");
const configPath = join(state, "ingest-quickstart.json");
// The rules the seed step saves as sources; the worker's own file has none.
const sourcesPath = join(state, "ingest-sources.json");
const GROUP = "quickstart";
const TRACKER = "http://127.0.0.1:8790";
const enable =
  "set KBL_INGEST_REPOS=OWNER/NAME[,OWNER/NAME] (optionally KBL_INGEST_LABELS=a,b to take only labelled issues, and KBL_INGEST_MODE=admit to let agents triage them), export GITHUB_TOKEN or run `gh auth login`, then run dev/quickstart.sh again";

function describe() {
  if (!existsSync(configPath)) return `ingest:         off; to follow GitHub issues, ${enable}`;
  const { rules } = JSON.parse(readFileSync(sourcesPath, "utf8"));
  const what = rules.map((r) => `${r.repo} (${r.labels_all.length ? `labels ${r.labels_all.join("+")}` : "every open issue"}, ${r.mode === "admit" ? "agents triage" : "review in Triage"})`);
  return `ingest:         following ${what.join(", ")}; dev/logs.sh ingest shows its check and polls`;
}

if (process.argv.includes("--seed")) {
  const person = Object.keys(JSON.parse(readFileSync(join(state, "tracker-tokens.json"), "utf8")).people)[0];
  const call = async (method, path, body) => {
    const res = await fetch(`${TRACKER}${path}`, { method, headers: { authorization: `Bearer ${person}`, "content-type": "application/json" }, body: JSON.stringify(body) });
    if (!res.ok && res.status !== 409) throw new Error(`${method} ${path} -> ${res.status}: ${await res.text()}`);
    return res.status;
  };
  // Sources need org format 3, and a new org log starts below it. The tracker may not hold
  // the org's writer lease yet, which answers 503.
  for (let tries = 0; ; tries++) {
    try {
      await call("POST", "/v1/org/records", { record: { kind: "format_raised", to: 3 } });
      break;
    } catch (e) {
      if (tries >= 30) throw e;
      await new Promise((r) => setTimeout(r, 1000));
    }
  }
  if (!existsSync(sourcesPath)) process.exit(0);
  const me = await (await fetch(`${TRACKER}/v1/me`, { headers: { authorization: `Bearer ${person}` } })).json();
  const team = encodeURIComponent(me.teams[0].team);
  const { rules } = JSON.parse(readFileSync(sourcesPath, "utf8"));
  await call("POST", `/v1/teams/${team}/connections`, { name: GROUP, vendor: "github", group: GROUP, pool: GROUP, secret: "none" });
  await call("POST", `/v1/teams/${team}/sources`, {
    connection: GROUP,
    sources: rules.map((r) => ({ source: `github:${r.repo}`, level: "read", rules: [r] })),
  });
  // Saved paused; the worker takes them once they run.
  await call("POST", `/v1/teams/${team}/sources/resume`, { sources: rules.map((r) => `github:${r.repo}`) });
  console.log(`quick start: ${rules.length} source(s) added to the tracker for ingest`);
  process.exit(0);
}

if (process.argv.includes("--summary")) {
  console.log(describe());
  process.exit(0);
}

const off = (why) => {
  console.log(`quick start: ingest is off: ${why}`);
  process.exit(0);
};

let rules;
try {
  rules = buildRules({ repos: process.env.KBL_INGEST_REPOS, labels: process.env.KBL_INGEST_LABELS, mode: process.env.KBL_INGEST_MODE, cap: process.env.KBL_INGEST_CAP ? Number(process.env.KBL_INGEST_CAP) : undefined });
} catch (e) {
  console.error(e.message.startsWith("KBL_") ? e.message : `KBL_INGEST_REPOS: ${e.message}`);
  process.exit(1);
}
if (!rules.length) off(`no repositories. To follow GitHub issues, ${enable}.`);

const { token, from } = hostGithubToken();
if (!token) off(`KBL_INGEST_REPOS is set but there is no GitHub token. Export GITHUB_TOKEN or run \`gh auth login\`, then run dev/quickstart.sh again.`);

const trackerToken = ingestTrackerToken(join(state, "tracker-tokens.json"));
if (!trackerToken) {
  console.error("dev/state/tracker-tokens.json has no ingest token; dev/quickstart-tokens.sh writes it first");
  process.exit(1);
}

const secret = (name, text) => writeFileSync(join(state, name), `${text}\n`, { mode: 0o600 });
secret("github-token", token);
secret("ingest-tracker.token", trackerToken);
// The paths are the container's: dev/ingest-entrypoint.sh copies the token
// into /run/kbl, where the unprivileged user can read it.
const config = ingestConfig({ trackerUrl: "http://tracker:8790", github: { token_file: "/run/kbl/github-token" }, rules: [], group: GROUP });
writeFileSync(configPath, `${JSON.stringify(config, null, 2)}\n`);
writeFileSync(sourcesPath, `${JSON.stringify({ rules }, null, 2)}\n`);
console.log(`quick start: ingest uses the GitHub token from ${from}`);
console.log(describe());
