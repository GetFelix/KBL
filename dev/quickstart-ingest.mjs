#!/usr/bin/env node
// Sets up the quick start's ingest container (dev/up.sh runs this). It follows
// the repositories in KBL_INGEST_REPOS (OWNER/NAME, comma-separated) and takes
// their issues carrying every label in KBL_INGEST_LABELS (default agent-ok;
// empty means no label filter). The GitHub token is $GITHUB_TOKEN, else
// `gh auth token`.
//
// With both, it writes into dev/state: github-token and ingest-tracker.token
// (ingest's tracker token), mode 600, and ingest-quickstart.json (the config, which names
// the token files). Without either, it writes none of them and the container
// exits at once, saying so (dev/ingest-entrypoint.sh). The token is never printed.
//
//   node dev/quickstart-ingest.mjs            write the files, print what ingest will do
//   node dev/quickstart-ingest.mjs --summary  print it again from the files written
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { buildRules, hostGithubToken, ingestConfig, ingestTrackerToken } from "./lib/ingest-rule.mjs";

const state = join(dirname(fileURLToPath(import.meta.url)), "state");
const configPath = join(state, "ingest-quickstart.json");
const enable =
  "set KBL_INGEST_REPOS=OWNER/NAME[,OWNER/NAME] (and KBL_INGEST_LABELS, default agent-ok), export GITHUB_TOKEN or run `gh auth login`, then run dev/quickstart.sh again";

function describe() {
  if (!existsSync(configPath)) return `ingest:         off; to follow GitHub issues, ${enable}`;
  const { rules } = JSON.parse(readFileSync(configPath, "utf8"));
  const what = rules.map((r) => (r.labels_all.length ? `${r.repo} (labels ${r.labels_all.join("+")})` : `${r.repo} (every issue)`));
  return `ingest:         following ${what.join(", ")}; dev/logs.sh ingest shows its check and polls`;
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
  rules = buildRules({ repos: process.env.KBL_INGEST_REPOS, labels: process.env.KBL_INGEST_LABELS });
} catch (e) {
  console.error(`KBL_INGEST_REPOS: ${e.message}`);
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
const config = ingestConfig({ trackerUrl: "http://tracker:8790", github: { token_file: "/run/kbl/github-token" }, rules });
writeFileSync(configPath, `${JSON.stringify(config, null, 2)}\n`);
console.log(`quick start: ingest uses the GitHub token from ${from}`);
console.log(describe());
