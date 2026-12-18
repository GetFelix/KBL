#!/usr/bin/env node
// Sets up the quick start's ingest container (dev/up.sh runs this). The worker
// always runs: it is tracker-managed (its file names the group "quickstart" and no
// rules), so it polls whatever Settings > Sources holds for that group.
//
// Its GitHub credential comes from one of two places. A token on this machine
// ($GITHUB_TOKEN, else `gh auth token`) goes into the worker's own file, as before.
// Without one, the worker waits, and the Sources page says it needs a token: a
// token or GitHub App key pasted under Connections is sealed in the page to the
// worker's key and picked up within a minute, with no restart. The worker's key
// is made here (X25519, dev/state/ingest-worker.key, mode 600) and its public half
// registered for the group by --seed.
//
// KBL_INGEST_REPOS (OWNER/NAME, comma-separated) also adds those repositories as
// sources, importing every open issue of each to wait in Triage for a person (mode
// propose). KBL_INGEST_LABELS takes only issues carrying every label listed,
// KBL_INGEST_MODE=admit also queues triage for agents, and KBL_INGEST_CAP raises the
// rule's 500 open issue cap.
//
// It writes into dev/state: ingest-tracker.token, ingest-worker.key and, with a host
// token, github-token, all mode 600; and ingest-quickstart.json (the config, which
// names those files). No token or key is ever printed.
//
//   node dev/quickstart-ingest.mjs            write the files, print what ingest will do
//   node dev/quickstart-ingest.mjs --summary  print it again from the files written
//   node dev/quickstart-ingest.mjs --seed     register the worker key, add the connection and any sources
//
// A worker with rules in its file would instead keep the team's sources closed to
// the dashboard (config_conflict).
import { generateKeyPairSync } from "node:crypto";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { buildRules, hostGithubToken, ingestConfig, ingestTrackerToken } from "./lib/ingest-rule.mjs";

const state = join(dirname(fileURLToPath(import.meta.url)), "state");
const configPath = join(state, "ingest-quickstart.json");
// The rules the seed step saves as sources; the worker's own file has none.
const sourcesPath = join(state, "ingest-sources.json");
const GROUP = "quickstart";
const TRACKER = "http://127.0.0.1:8790";
const keyPath = join(state, "ingest-worker.key");
const publicPath = join(state, "ingest-worker.pub");
const followHint = "set KBL_INGEST_REPOS=OWNER/NAME[,OWNER/NAME] (optionally KBL_INGEST_LABELS=a,b and KBL_INGEST_MODE=admit) before dev/quickstart.sh, or add sources in Settings > Sources";

function describe() {
  if (!existsSync(configPath)) return "ingest:         off; dev/quickstart.sh sets it up";
  const access = existsSync(join(state, "github-token"))
    ? "GitHub token from this machine"
    : "no GitHub token yet: paste one under Settings > Sources > Connections > quickstart > Set access";
  if (!existsSync(sourcesPath)) return `ingest:         running, no sources yet (${followHint}); ${access}`;
  const { rules } = JSON.parse(readFileSync(sourcesPath, "utf8"));
  const what = rules.map((r) => `${r.repo} (${r.labels_all.length ? `labels ${r.labels_all.join("+")}` : "every open issue"}, ${r.mode === "admit" ? "agents triage" : "review in Triage"})`);
  return `ingest:         following ${what.join(", ")}; ${access}; dev/logs.sh ingest shows its polls`;
}

if (process.argv.includes("--seed")) {
  const person = Object.keys(JSON.parse(readFileSync(join(state, "tracker-tokens.json"), "utf8")).people)[0];
  const call = async (method, path, body) => {
    const res = await fetch(`${TRACKER}${path}`, { method, headers: { authorization: `Bearer ${person}`, "content-type": "application/json" }, body: JSON.stringify(body) });
    if (!res.ok && res.status !== 409) throw new Error(`${method} ${path} -> ${res.status}: ${await res.text()}`);
    return res.status;
  };
  // Sources need org format 3 and worker keys format 5, and a new org log starts below
  // both. The tracker may not hold the org's writer lease yet, which answers 503.
  for (let tries = 0; ; tries++) {
    try {
      await call("POST", "/v1/org/records", { record: { kind: "format_raised", to: 5 } });
      break;
    } catch (e) {
      if (tries >= 30) throw e;
      await new Promise((r) => setTimeout(r, 1000));
    }
  }
  const me = await (await fetch(`${TRACKER}/v1/me`, { headers: { authorization: `Bearer ${person}` } })).json();
  const team = encodeURIComponent(me.teams[0].team);
  await call("POST", `/v1/teams/${team}/worker-keys/${GROUP}`, { key: readFileSync(publicPath, "utf8").trim() });
  // secret none: a host token is in the worker's own file; without one, the page's
  // Set access seals one to the key just registered.
  // Only once: a second run must not drop a token pasted since.
  const listed = await (await fetch(`${TRACKER}/v1/teams/${team}/connections`, { headers: { authorization: `Bearer ${person}` } })).json();
  if (!(listed.connections ?? []).some((c) => c.name === GROUP)) {
    await call("POST", `/v1/teams/${team}/connections`, { name: GROUP, vendor: "github", group: GROUP, pool: GROUP, secret: "none" });
  }
  if (!existsSync(sourcesPath)) process.exit(0);
  const { rules } = JSON.parse(readFileSync(sourcesPath, "utf8"));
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

let rules;
try {
  rules = buildRules({ repos: process.env.KBL_INGEST_REPOS, labels: process.env.KBL_INGEST_LABELS, mode: process.env.KBL_INGEST_MODE, cap: process.env.KBL_INGEST_CAP ? Number(process.env.KBL_INGEST_CAP) : undefined });
} catch (e) {
  console.error(e.message.startsWith("KBL_") ? e.message : `KBL_INGEST_REPOS: ${e.message}`);
  process.exit(1);
}

const trackerToken = ingestTrackerToken(join(state, "tracker-tokens.json"));
if (!trackerToken) {
  console.error("dev/state/tracker-tokens.json has no ingest token; dev/quickstart-tokens.sh writes it first");
  process.exit(1);
}

const secret = (name, text) => writeFileSync(join(state, name), `${text}\n`, { mode: 0o600 });
secret("ingest-tracker.token", trackerToken);
// The worker's key, as `kbl-ingest key` writes it: the X25519 secret, base64.
const b64 = (s) => Buffer.from(s, "base64url").toString("base64");
// Kept across runs, so a token pasted earlier still opens for this worker.
if (!existsSync(keyPath) || !existsSync(publicPath)) {
  const { publicKey, privateKey } = generateKeyPairSync("x25519");
  secret("ingest-worker.key", b64(privateKey.export({ format: "jwk" }).d));
  writeFileSync(publicPath, `${b64(publicKey.export({ format: "jwk" }).x)}\n`);
}

const { token, from } = hostGithubToken();
if (token) secret("github-token", token);
// The paths are the container's: dev/ingest-entrypoint.sh copies the files
// into /run/kbl, where the unprivileged user can read them.
const config = ingestConfig({ trackerUrl: "http://tracker:8790", github: token ? { token_file: "/run/kbl/github-token" } : {}, rules: [], group: GROUP });
config.key_file = "/run/kbl/ingest-worker.key";
writeFileSync(configPath, `${JSON.stringify(config, null, 2)}\n`);
if (rules.length) writeFileSync(sourcesPath, `${JSON.stringify({ rules }, null, 2)}\n`);
else rmSync(sourcesPath, { force: true });
console.log(token ? `quick start: ingest uses the GitHub token from ${from}` : "quick start: no GitHub token on this machine; ingest waits for one pasted in Settings > Sources");
console.log(describe());
