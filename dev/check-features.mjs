// Runs a feature space against the dev stack and attacks it:
//   1. two deciders commit against the same ruling set at once: exactly one
//      ruling lands and the other is told `rulings_moved`;
//   2. a proposal that claims to come from upstream is refused when its source,
//      repo or issue is not the feature's, when an agent source rides on
//      ingest's token, when a person or an agent writes it, and a caller cannot
//      take an `fx-` id; a good one from ingest is taken as the control;
//   3. a closed feature refuses a proposal, a ruling and an upstream proposal,
//      and writes nothing;
//   4. the tracker's feature counters say what happened.
//
//   cargo build -p kbl-tool -p kbl-tracker && node dev/check-features.mjs
import { createHash } from "node:crypto";
import {
  check,
  giveUpAfter,
  killAll,
  raiseFormat,
  startTracker,
  TRACKER_URL,
  workLog,
} from "./lib/stack.mjs";

// A repo of its own, so records from an earlier run on the same stack do not count.
const REPO = `check/features-${Date.now().toString(36)}`;
const ISSUE = `${REPO}#9`;
const METRICS = "127.0.0.1:19790";
const tokens = {
  agents: { "tok-w1": "w1" },
  people: { "tok-gab": "gab", "tok-ana": "ana" },
  ingest: { "tok-ing": "ingest" },
};

giveUpAfter(120, "the features check");

// The status and body of a call, whatever the answer.
async function call(token, path, body) {
  const response = await fetch(`${TRACKER_URL}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
  });
  return { status: response.status, body: await response.json().catch(() => ({})) };
}
const text = (r) => JSON.stringify(r.body);
const refusedWith = (r, why) => r.status >= 400 && text(r).includes(why);

const upstream = (comment, over = {}) => ({
  kind: "upstream",
  source: "github",
  repo: REPO,
  issue: ISSUE,
  comment,
  author: "lee",
  url: `https://github.com/${REPO}/issues/9#issuecomment-${comment}`,
  digest: `b-${createHash("sha256").update(comment).digest("base64url")}`,
  marked_by: "ana",
  ...over,
});
const proposed = (feature, source) => ({
  kind: "ruling_proposed",
  item: feature,
  p: 0,
  title: "Keep windows per stream",
  text: "Each stream has its own window.",
  ...(source ? { source } : {}),
});
const viaIngest = (record) => call("tok-ing", "/v1/ingest/records", { record });
const viaRecords = (token, record) => call(token, "/v1/work/records", { record });

async function newFeature(title) {
  const made = await call("tok-gab", "/v1/work/features", { title, repo: REPO, upstream: ISSUE });
  check(made.status === 200 && made.body.item, `a feature was created: ${text(made)}`);
  return made.body.item;
}
const versionOf = async (feature) => (await call("tok-gab", "/v1/work/features/get", { feature })).body.version;
const onLog = (feature, kind) => workLog().filter((r) => r.kind === kind && r.item === feature);

const tracker = await startTracker(tokens, { KBL_TRACKER_METRICS_LISTEN: METRICS });
try {
  await raiseFormat("tok-gab", 30);
  const feature = await newFeature("Retention windows");

  // 1. Two deciders race on one version of the ruling set.
  const version = await versionOf(feature);
  const commit = (token, title) =>
    call(token, "/v1/work/features/rulings/commit", {
      feature,
      title,
      text: `${title}, in full`,
      expected_version: version,
    });
  const raced = await Promise.all([commit("tok-gab", "Per stream"), commit("tok-ana", "Per tenant")]);
  const won = raced.filter((r) => r.status === 200);
  const lost = raced.filter((r) => r.status !== 200);
  check(won.length === 1 && lost.length === 1, `exactly one of two racing commits won: ${raced.map(text).join(" | ")}`);
  check(refusedWith(lost[0], "rulings_moved") && lost[0].status === 409, `the loser was told rulings_moved: ${text(lost[0])}`);
  check(onLog(feature, "ruling_committed").length === 1, "the log holds exactly one ruling");

  // 2. Forged upstream proposals. A good one from ingest goes in first, so the
  // refusals below are about the forgery and not a broken request.
  const good = await viaIngest(proposed(feature, upstream("1001")));
  check(good.status === 200, `ingest's own proposal was taken: ${text(good)}`);
  const proposals = () => onLog(feature, "ruling_proposed").length;
  check(proposals() === 1, "one upstream proposal is on the log");
  const forgeries = [
    ["a source that is not the feature's", viaIngest(proposed(feature, upstream("1002", { source: "gitlab" }))), "bad_spec"],
    ["a repo that is not the feature's", viaIngest(proposed(feature, upstream("1003", { repo: "other/repo" }))), "bad_spec"],
    ["an issue that is not the feature's", viaIngest(proposed(feature, upstream("1004", { issue: `${REPO}#10` }))), "bad_spec"],
    ["a comment already proposed", viaIngest(proposed(feature, upstream("1001"))), "duplicate"],
    [
      "an agent's source on ingest's token",
      viaIngest(proposed(feature, { kind: "agent", agent: "w1", item: "a1", attempt: 1 })),
      "not_allowed",
    ],
    ["no source at all on ingest's token", viaIngest(proposed(feature, null)), "not_allowed"],
    ["a person writing an upstream source through the record route", viaRecords("tok-gab", proposed(feature, upstream("1005"))), "org_admin_only"],
    ["an agent writing an upstream source", viaRecords("tok-w1", proposed(feature, upstream("1006"))), "org_admin_only"],
    [
      "an item id the fold derives",
      viaRecords("tok-gab", { kind: "proposed", item: "fx-forged", key: "forged", work: "fix", title: "x" }),
      "feature_item",
    ],
  ];
  for (const [what, pending, why] of await Promise.all(forgeries.map(async ([w, p, y]) => [w, await p, y]))) {
    check(pending.status >= 400, `${what} was refused: ${text(pending)}`);
    if (why) check(refusedWith(pending, why), `${what} was refused as ${why}: ${text(pending)}`);
  }
  check(proposals() === 1, "no forged proposal reached the log");
  check(!workLog().some((r) => r.item === "fx-forged"), "no item took a derived id");

  // 3. A closed feature takes nothing new.
  const closed = await newFeature("Closed before it started");
  const closedVersion = await versionOf(closed);
  const shut = await call("tok-gab", "/v1/work/features/close", { feature: closed, reason: "on hold" });
  check(shut.status === 200, `the feature was closed: ${text(shut)}`);
  const length = workLog().length;
  const attempts = [
    ["a proposal", call("tok-gab", "/v1/work/features/rulings/propose", { feature: closed, title: "T", text: "x" })],
    [
      "a ruling",
      call("tok-gab", "/v1/work/features/rulings/commit", { feature: closed, title: "T", text: "x", expected_version: closedVersion }),
    ],
    ["a ruling by a second decider", call("tok-ana", "/v1/work/features/rulings/commit", { feature: closed, title: "T", text: "x", expected_version: closedVersion })],
    ["an upstream proposal", viaIngest(proposed(closed, upstream("2001")))],
  ];
  for (const [what, pending] of attempts) {
    const r = await pending;
    check(refusedWith(r, "feature_closed"), `${what} on a closed feature was refused as feature_closed: ${text(r)}`);
  }
  check(workLog().length === length, "the closed feature's refusals wrote nothing");

  // 4. The counters say the same, with no feature or person in a label.
  const scrape = await (await fetch(`http://${METRICS}/metrics`)).text();
  const count = (name, ...has) =>
    scrape
      .split("\n")
      .filter((l) => l.startsWith(`${name}{`) && has.every((h) => l.includes(h)))
      .reduce((n, l) => n + Number(l.slice(l.lastIndexOf(" "))), 0);
  const acts = "kbl_tracker_feature_acts_total";
  check(count(acts, 'act="commit"', 'outcome="ok"') === 1, "one commit was counted as ok");
  check(count(acts, 'act="commit"', 'outcome="refused"') === 3, "three refused commits were counted: the race loser and two on the closed feature");
  check(count("kbl_tracker_feature_upstream_total", 'outcome="relayed"') === 1, "one upstream proposal was counted as relayed");
  check(count("kbl_tracker_feature_upstream_total", 'outcome="refused"') >= 5, "the refused upstream proposals were counted");
  check(!scrape.split("\n").some((l) => l.startsWith("kbl_tracker_feature") && (l.includes(feature) || l.includes("ana"))), "no feature or person is a label");
  console.log("feature checks passed");
} finally {
  tracker.kill();
  killAll();
}
