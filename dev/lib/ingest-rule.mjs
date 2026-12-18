// The ingest config the dev scripts write: dev/ingest.mjs for a worker on the
// host, and dev/quickstart-ingest.mjs for the quick start's ingest container.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

const list = (text) => (text ?? "").split(",").map((l) => l.trim()).filter(Boolean);

/** A GitHub repository name, OWNER/NAME. */
export const REPO_PATTERN = /^[\w.-]+\/[\w.-]+$/;

/**
 * `labels` is the --labels (or old --label) text, undefined when not given. With no
 * label flag the default is `agent-ok` only when no other filter narrows the rule;
 * an explicit empty --labels means no label filter at all.
 */
export function buildRule({ repo, labels, excludeLabel, milestone, cap, mode = "admit", triage = "run" }) {
  const excluded = list(excludeLabel);
  const labelsAll = labels !== undefined ? list(labels) : excluded.length || milestone ? [] : ["agent-ok"];
  const parts = [];
  if (labelsAll.length) parts.push(labelsAll.join("+"));
  if (excluded.length) parts.push(`without ${excluded.join("+")}`);
  if (milestone) parts.push(`milestone ${milestone}`);
  const rule = { name: parts.join(", ") || repo, repo, mode, labels_all: labelsAll };
  if (triage === "skip") rule.triage = "skip";
  if (excluded.length) rule.labels_excluded = excluded;
  if (milestone) rule.milestone = milestone;
  if (cap !== undefined) rule.cap = cap;
  return rule;
}

/**
 * One rule per repository in `repos` (comma-separated OWNER/NAME), each with
 * the same labels and mode, and a cap of 500 open roots (matches over it wait upstream until
 * roots close; `cap` raises it). With no labels the rule has no label filter, and with
 * the default mode, `propose`, every open issue waits in Triage for a person: the
 * quick start imports everything, and you choose what runs. `labels` narrows it;
 * `mode: "admit"` also queues triage for agents. Rule names must differ, so each
 * starts with its repo. Throws on a name that is not OWNER/NAME or a mode that is
 * neither propose nor admit.
 */
export function buildRules({ repos, labels, mode, cap = 500 }) {
  const names = [...new Set(list(repos))];
  const bad = names.filter((r) => !REPO_PATTERN.test(r));
  if (bad.length) throw new Error(`not OWNER/NAME: ${bad.join(", ")}`);
  if (!Number.isInteger(cap) || cap < 1) throw new Error(`KBL_INGEST_CAP is a whole number of 1 or more, not ${cap}`);
  const m = (mode ?? "").trim() || "propose";
  if (m !== "propose" && m !== "admit") throw new Error(`KBL_INGEST_MODE is propose or admit, not ${m}`);
  return names.map((repo) => {
    const rule = buildRule({ repo, labels: labels ?? "", mode: m, cap });
    if (rule.name !== repo) rule.name = `${repo} ${rule.name}`;
    return rule;
  });
}

/** The whole config. It holds no secret: `github` names a token file or variable. */
export function ingestConfig({ trackerUrl, github, rules, group }) {
  const tracker = { url: trackerUrl, token_env: "KBL_INGEST_TOKEN", ...(group ? { group } : {}) };
  // A tracker-managed worker has a group and no rules key at all.
  return rules.length ? { tracker, github, rules } : { tracker, github };
}

/** The ingest worker's tracker token from the quick start's token file, or undefined. */
export function ingestTrackerToken(tokensPath) {
  if (!existsSync(tokensPath)) return undefined;
  return Object.keys(JSON.parse(readFileSync(tokensPath, "utf8")).ingest ?? {})[0];
}

/**
 * A GitHub token from this machine: $GITHUB_TOKEN, else `gh auth token` when gh
 * is installed and signed in. Returns `{ token, from }`, or `{}` when neither has one.
 */
export function hostGithubToken(env = process.env) {
  const fromEnv = env.GITHUB_TOKEN?.trim();
  if (fromEnv) return { token: fromEnv, from: "GITHUB_TOKEN" };
  const gh = spawnSync("gh", ["auth", "token"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const fromGh = gh.status === 0 ? gh.stdout.trim() : "";
  return fromGh ? { token: fromGh, from: "gh auth token" } : {};
}
