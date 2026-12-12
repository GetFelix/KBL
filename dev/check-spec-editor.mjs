// Runs a feature's docs against the dev stack and attacks them, with the real
// kbl-ingest and a stand-in for GitHub (dev/lib/spec-editor.mjs):
//   1. ingest reads every linked file at the default branch's head: parse bombs
//      (a model nested past 64 levels, an API past 50,000 nodes, a design past
//      256 KiB, a billion-laughs YAML) end as codes or an empty summary, and a
//      hostile Markdown and Mermaid file give slugs and the one plain binding,
//      with none of their text on the log;
//   2. the flow overlay puts the item that changes the bound file on its step;
//   3. two items whose docs depend on each other: one derived edge applies, the
//      other closes a cycle and is skipped, and the light says so;
//   4. a forged call graph on `kbl-index` is recorded as refused, forged files
//      sent to the tracker are refused with their code, a forged
//      `code_index_read` is refused, and a good file and record are taken;
//   5. a save makes a pull request as the person; after someone else pushes to
//      its branch, an update is a conflict, GitHub's branch is left where they
//      put it, and the text is never on the log;
//   6. the tracker's spec-editor metrics say what happened, with no feature,
//      repo or person in a label.
//
//   cargo build -p kbl-tool -p kbl-tracker -p kbl-ingest && node dev/check-spec-editor.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  callGraph,
  fakeGitHub,
  forgedGraphs,
  GOOD_NODES,
  HEAD,
  repoFiles,
  scraped,
} from "./lib/spec-editor.mjs";
import { check, giveUpAfter, killAll, raiseFormat, sleep, startTracker, TRACKER_URL, workLog } from "./lib/stack.mjs";

const INGEST = process.env.KBL_INGEST || "target/debug/kbl-ingest";
// A repo of its own, so records from an earlier run on the same stack do not count.
const RUN = Date.now().toString(36);
const REPO = `check/spec-${RUN}`;
const METRICS = "127.0.0.1:19791";
const SECRET = "check-app-secret";
const GH_TOKEN = `ghu_${"c".repeat(36)}`;
const tokens = { people: { "tok-gab": "gab" }, ingest: { "tok-ing": "ingest" } };
// What only the saved text holds, to look for on the log.
const MARK = `x-kbl-check-${RUN}`;
const HOSTILE = ["<script", "javascript:", "onerror", "evil.example.com", "tracker.example.com", "‮", "/etc/passwd", "/etc/shadow"];

giveUpAfter(240, "the spec editor check");

const files = repoFiles();
const forged = callGraph(HEAD, GOOD_NODES, [[0, 7]]);
const gh = fakeGitHub({ repo: REPO, files, index: new Map([[HEAD, forged]]), token: GH_TOKEN, secret: SECRET });
const github = createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    const out = gh.answer(req.method, req.url, req.headers, Buffer.concat(chunks).toString("utf8"));
    res.writeHead(out.status, out.headers);
    res.end(out.body);
  });
});
await new Promise((resolve) => github.listen(0, "127.0.0.1", resolve));
const GH = `http://127.0.0.1:${github.address().port}`;

const dir = mkdtempSync(join(tmpdir(), "spec-editor-"));
writeFileSync(join(dir, "secret"), `${SECRET}\n`, { mode: 0o600 });
const saveFile = join(dir, "save.json");
writeFileSync(
  saveFile,
  JSON.stringify({ client_id: "Iv1.check", client_secret_file: "secret", public_url: TRACKER_URL, web_url: GH, api_url: GH }),
);
const ingestFile = join(dir, "ingest.json");
writeFileSync(
  ingestFile,
  JSON.stringify({
    tracker: { url: TRACKER_URL, token_env: "KBL_CHECK_INGEST_TOKEN" },
    github: { api: GH, token_env: "KBL_CHECK_GITHUB_TOKEN" },
    rules: [{ name: "spec-check", repo: REPO, mode: "admit", labels_all: ["agent-ok"] }],
  }),
);

// Async, so the stand-in GitHub on this process's event loop can answer.
async function pollOnce() {
  const child = spawn(INGEST, ["--config", ingestFile, "--once"], {
    env: { ...process.env, KBL_CHECK_INGEST_TOKEN: "tok-ing", KBL_CHECK_GITHUB_TOKEN: "unused" },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const code = await new Promise((resolve) => child.on("exit", resolve));
  if (code !== 0) throw new Error(`kbl-ingest --once exited with ${code}`);
}

// The status and body of a call, whatever the answer.
async function call(token, path, body, raw) {
  const response = await fetch(`${TRACKER_URL}${path}`, {
    method: "POST",
    headers: { "content-type": raw ? "application/octet-stream" : "application/json", authorization: `Bearer ${token}` },
    body: raw ?? JSON.stringify(body),
  });
  return { status: response.status, body: await response.json().catch(() => ({})), headers: response.headers };
}
const text = (r) => JSON.stringify(r.body);
const refusedWith = (r, why) => r.status >= 400 && text(r).includes(why);
async function must(token, path, body) {
  const r = await call(token, path, body);
  if (r.status !== 200) throw new Error(`${path}: ${r.status} ${text(r)}`);
  return r.body;
}
const docsOf = (feature) => must("tok-gab", "/v1/work/features/docs/get", { feature });
const ofFeature = (feature) => workLog().filter((r) => r.item === feature || r.item?.startsWith(`${feature}-`));

// One save as gab: start, authorize at the stand-in, come back with the
// browser's cookie. Where the browser lands.
async function save(feature, base, mode, code, savedText) {
  const started = await call("tok-gab", "/v1/work/features/docs/save", {
    feature,
    doc: 1,
    base,
    text: savedText,
    mode,
    return: "/?feature=x#docs",
  });
  if (started.status !== 200) return { refused: started };
  const cookie = (started.headers.getSetCookie?.() ?? [started.headers.get("set-cookie")])
    .find((c) => c?.startsWith("kbl_save="))
    ?.split(";")[0];
  check(cookie, "a save sets its binding cookie");
  const at = gh.authorize(started.body.authorize_url, code);
  const back = await fetch(`${TRACKER_URL}/v1/docs/save/callback?code=${at.code}&state=${encodeURIComponent(at.state)}`, {
    headers: { cookie },
    redirect: "manual",
  });
  check(back.status === 302, `GitHub's return was answered with a redirect: ${back.status}`);
  return { to: back.headers.get("location") ?? "" };
}

const tracker = await startTracker(tokens, { KBL_TRACKER_METRICS_LISTEN: METRICS, KBL_SAVE_FILE: saveFile });
try {
  await raiseFormat("tok-gab", 30);
  await raiseFormat("tok-gab", 31);
  const feature = (await must("tok-gab", "/v1/work/features", { title: "Retention windows", repo: REPO })).item;
  check(feature, `a feature was created on ${REPO}`);
  const doc = {};
  for (const [path, f] of Object.entries(files)) {
    const made = await must("tok-gab", "/v1/work/features/docs/link", { feature, doc_kind: f.kind, repo: REPO, path, title: path });
    doc[path] = made.doc;
  }
  check(doc["spec/orders.yaml"] === 1, "the API is doc 1, which the save writes");
  const X = `${feature}-x`;
  const Y = `${feature}-y`;
  for (const [item, key] of [[X, "x"], [Y, "y"]]) {
    await must("tok-gab", "/v1/work/records", {
      record: { kind: "proposed", item, parent: feature, key: `spec-check-${RUN}-${key}`, work: "test", title: `item ${key}` },
    });
  }
  // X changes the API; Y changes the model the API returns and reads the API.
  for (const [item, path, role] of [
    [X, "spec/orders.yaml", "changes"],
    [Y, "spec/order.json", "changes"],
    [Y, "spec/orders.yaml", "reads"],
  ]) {
    await must("tok-gab", "/v1/work/features/docs/items", { feature, item, doc: doc[path], role });
  }

  // 1. Ingest reads every linked file at the head.
  await pollOnce();
  const reads = new Map(
    ofFeature(feature)
      .filter((r) => r.kind === "doc_read")
      .map((r) => [r.a, r]),
  );
  for (const [path, f] of Object.entries(files)) {
    const r = reads.get(doc[path]);
    check(r?.commit === HEAD, `${path} was read at the default branch's head`);
    if (f.error) check(r.error === f.error && !r.summary, `${path} ended as ${f.error}: ${JSON.stringify(r.error)}`);
    else check(!r.error && r.summary, `${path} gave a summary`);
  }
  check(JSON.stringify(reads.get(doc["spec/laughs.yaml"]).summary) === "{}", "the billion-laughs file gave an empty summary and expanded nothing");
  check(
    JSON.stringify(reads.get(doc["spec/orders.yaml"]).summary.ops) === JSON.stringify([{ key: "GET /orders", returns: ["spec/order.json"] }]),
    "the API's one operation returns the model",
  );
  const md = reads.get(doc["docs/spec.md"]).summary;
  check(md.sections.every((s) => /^[a-z0-9-]+$/.test(s)) && JSON.stringify(md.covers) === "[1]", `the hostile Markdown gave slugs and its marker only: ${JSON.stringify(md)}`);
  // Compared field by field: the record keeps the struct's field order, not the alphabetical order of a JSON value.
  const nodes = reads.get(doc["docs/orders.mmd"]).summary.nodes ?? [];
  check(
    nodes.length === 1 && nodes[0].id === "A" && nodes[0].doc === "spec/orders.yaml" && nodes[0].section === "GET /orders",
    `the hostile flow bound its one plain step and none that leaves the repo: ${JSON.stringify(nodes)}`,
  );
  const logged = JSON.stringify(ofFeature(feature));
  for (const h of HOSTILE) check(!logged.includes(h), `no ${JSON.stringify(h)} from a file is on the log`);
  const docs = await docsOf(feature);
  const failing = docs.docs.filter((d) => d.failing).map((d) => `${d.path}:${d.error.code}`).sort();
  check(
    JSON.stringify(failing) === JSON.stringify(["spec/deep.json:too_deep", "spec/huge.md:too_large", "spec/wide.yaml:too_large"]),
    `the docs page names each failed read: ${failing}`,
  );

  // 2. The flow overlay.
  const flow = docs.flows.find((f) => f.path === "docs/orders.mmd");
  check(
    flow?.steps.length === 1 && flow.steps[0].id === "A" && JSON.stringify(flow.steps[0].items.map((i) => i.item)) === JSON.stringify([X]),
    `the flow's one step carries the item that changes its file: ${JSON.stringify(flow?.steps)}`,
  );

  // 3. A cycle through derived edges.
  const derived = docs.edges.filter((e) => e.kind === "derived").map((e) => `${e.item}<-${e.on}`);
  const skipped = docs.not_applied.filter((n) => n.cycle).map((n) => `${n.item}<-${n.on}`);
  check(JSON.stringify(derived) === JSON.stringify([`${X}<-${Y}`]), `X waits for Y through the API's model: ${derived}`);
  check(JSON.stringify(skipped) === JSON.stringify([`${Y}<-${X}`]), `Y's wait for X would close a cycle and is skipped: ${skipped}`);
  await must("tok-gab", "/v1/work/features/spec/link", { feature, repo: REPO, path: "docs/spec.md" });
  await must("tok-gab", "/v1/work/features/spec/publish", { feature, commit: HEAD });
  const light = (await must("tok-gab", "/v1/work/features/get", { feature })).light;
  check(light.light === "red", `the published feature's light is red: ${light.light}`);
  check(light.derived_skipped?.length === 1 && light.doc_errors?.length === 3, "the light names the skipped edge and the three failed reads");

  // 4. Forged call graphs.
  const indexRead = workLog().filter((r) => r.kind === "code_index_read" && r.repo === REPO);
  check(
    indexRead.length === 1 && indexRead[0].error === "dangling_edge" && indexRead[0].commit === HEAD && !indexRead[0].digest,
    `the forged file on kbl-index was recorded as dangling_edge: ${JSON.stringify(indexRead)}`,
  );
  const put = (token, body, commit = HEAD) =>
    call(token, `/v1/ingest/callgraphs?repo=${encodeURIComponent(REPO)}&commit=${commit}`, null, body);
  for (const [what, body, code] of forgedGraphs(HEAD)) {
    const r = await put("tok-ing", body);
    check(refusedWith(r, code), `${what} was refused as ${code}: ${text(r)}`);
  }
  const unwanted = await call("tok-ing", `/v1/ingest/callgraphs?repo=${encodeURIComponent(`other/spec-${RUN}`)}&commit=${HEAD}`, null, callGraph(HEAD, GOOD_NODES, []));
  check(refusedWith(unwanted, "not_wanted"), `a repo no feature names was refused: ${text(unwanted)}`);
  const asPerson = await put("tok-gab", callGraph(HEAD, GOOD_NODES, [[0, 1]]));
  check(asPerson.status === 403, `a person cannot send a call graph: ${asPerson.status}`);
  const good = await put("tok-ing", callGraph(HEAD, GOOD_NODES, [[0, 1]]));
  check(good.status === 200 && good.body.symbols === 3 && good.body.edges === 1, `a good file was stored: ${text(good)}`);
  const indexRecord = (over) => ({
    record: { kind: "code_index_read", repo: REPO, commit: HEAD, digest: good.body.digest, symbols: 3, edges: 1, ...over },
  });
  for (const [what, over] of [
    ["more symbols than the stored file", { symbols: 99 }],
    ["another commit", { commit: "a".repeat(40) }],
    ["a digest nothing stored", { digest: `b-${"A".repeat(43)}` }],
  ]) {
    const r = await call("tok-ing", "/v1/ingest/records", indexRecord(over));
    check(r.status >= 400, `a code_index_read naming ${what} was refused: ${text(r)}`);
  }
  const taken = await call("tok-ing", "/v1/ingest/records", indexRecord({}));
  check(taken.status === 200, `the code_index_read naming the stored file was taken: ${text(taken)}`);

  // 5. A save, someone else's push, and an update that must not overwrite it.
  const savedText = `${files["spec/orders.yaml"].text}${MARK}: true\n`;
  const first = await save(feature, HEAD, "new_pr", "code-1", savedText);
  check(first.to?.includes("saved=1"), `the first save made a pull request: ${first.to ?? text(first.refused)}`);
  check(gh.state.pulls.length === 1 && gh.state.blobs.some((b) => b.includes(MARK)), "GitHub got the text and one pull request");
  const [made] = gh.state.writes;
  const branch = made[1].replace(/^heads\//, "");
  check(branch.startsWith(`kbl/${feature}/1-`), `the branch is derived from the ids: ${branch}`);
  const head = (await docsOf(feature)).docs[0].pr.head;
  check(head === made[2], "the log holds the branch's head");
  const stale = await save(feature, HEAD, "update_pr", "code-2", savedText);
  check(refusedWith(stale.refused ?? {}, "conflict"), "an update on a base that is not the pull request's head is refused before GitHub");
  const theirs = gh.push(branch);
  // One save of a doc per person in ten seconds.
  await sleep(11_000);
  const writes = gh.state.writes.length;
  const second = await save(feature, head, "update_pr", "code-3", `${savedText}# again\n`);
  check(second.to?.includes("save_error=conflict"), `an update after someone else's push is a conflict: ${second.to ?? text(second.refused)}`);
  check(gh.state.refs.get(`heads/${branch}`) === theirs && gh.state.writes.length === writes, "the branch stays where they pushed it");
  const after = (await docsOf(feature)).docs[0];
  check(after.save.state === "failed" && after.save.code === "conflict" && after.pr.head === head, "the page says conflict and keeps the last pull request");
  check(!JSON.stringify(workLog()).includes(MARK), "the saved text is not on the log");

  // 6. The metrics, sampled about once a second.
  await sleep(2_000);
  const scrape = await (await fetch(`http://${METRICS}/metrics`)).text();
  check(scraped(scrape, "kbl_tracker_doc_saves_total", 'outcome="saved"') === 1, "one save was counted as saved");
  check(scraped(scrape, "kbl_tracker_doc_saves_total", 'outcome="conflict"') === 1, "one save was counted as a conflict");
  check(scraped(scrape, "kbl_tracker_feature_docs", 'kind="api"') >= 3, "the feature's API docs are counted");
  check(scraped(scrape, "kbl_tracker_derived_edges", 'state="skipped"') >= 1, "the skipped derived edge is counted");
  check(scraped(scrape, "kbl_tracker_derived_edges", 'state="applied"') >= 1, "the applied derived edge is counted");
  check(
    !scrape
      .split("\n")
      .some((l) => /^kbl_tracker_(doc|feature_docs|derived|link_proposal)/.test(l) && [feature, REPO, "gab"].some((n) => l.includes(n))),
    "no feature, repo or person is a label",
  );
  console.log("spec editor checks passed");
} finally {
  tracker.kill();
  killAll();
  github.close();
}
