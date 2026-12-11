// The stand-ins and fixtures of dev/check-spec-editor.mjs, checked with no
// stack: the check only proves something if its bombs are bombs, its forged
// graphs are forged one way each, and its GitHub refuses what GitHub refuses.
//   node --test dev/lib/spec-editor.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  callGraph,
  challengeOf,
  deepModel,
  fakeGitHub,
  forgedGraphs,
  GOOD_NODES,
  HEAD,
  laughs,
  MAX_DOC_BYTES,
  OTHER,
  repoFiles,
  scraped,
  wideApi,
} from "./spec-editor.mjs";

const REPO = "check/spec";
const bytes = (s) => Buffer.byteLength(s, "utf8");

test("each parse bomb passes one limit and only that one", () => {
  const deep = deepModel();
  assert.ok(bytes(deep) < MAX_DOC_BYTES);
  assert.ok((deep.match(/\{/g) ?? []).length > 64, "nested past the parser's depth");
  const wide = wideApi();
  assert.ok(bytes(wide) < MAX_DOC_BYTES, "under the byte limit, so the node limit is what stops it");
  assert.ok((wide.match(/,/g) ?? []).length > 50_000, "more nodes than the parser takes");
  const files = repoFiles();
  assert.ok(bytes(files["spec/huge.md"].text) > MAX_DOC_BYTES, "over the byte limit");
  // Ten aliases a level, nine levels: 10^9 strings if anything expanded it.
  const lol = laughs();
  assert.ok(bytes(lol) < 1024);
  assert.equal((lol.match(/\*a8/g) ?? []).length, 10);
});

test("every file a read must refuse names its code, and the rest are plain repo paths", () => {
  const files = repoFiles();
  const codes = Object.values(files).map((f) => f.error ?? "-").sort();
  assert.deepEqual(codes, ["-", "-", "-", "-", "-", "too_deep", "too_large", "too_large"]);
  for (const path of Object.keys(files)) assert.match(path, /^[a-z]+\/[a-z.]+$/);
  for (const f of Object.values(files)) assert.ok(["api", "model", "spec", "design", "flow"].includes(f.kind));
});

test("the hostile files carry what the check looks for on the log", () => {
  const files = repoFiles();
  const md = files["docs/spec.md"].text;
  for (const h of ["<script", "javascript:", "onerror", "evil.example.com", "tracker.example.com", "‮", "<!-- kbl: D1 -->"]) {
    assert.ok(md.includes(h), h);
  }
  const flow = files["docs/orders.mmd"].text;
  for (const h of ["click A", "%%{init", "onerror", "../../etc/passwd", "/etc/shadow", "%% kbl A -> spec/orders.yaml#GET /orders"]) {
    assert.ok(flow.includes(h), h);
  }
});

test("each forged graph breaks one rule of a file that is otherwise good", () => {
  const good = JSON.parse(callGraph(HEAD, GOOD_NODES, [[0, 1]]));
  assert.equal(good.format, "kbl-callgraph/1");
  assert.equal(good.nodes.length, 3);
  const forged = forgedGraphs(HEAD);
  assert.equal(new Set(forged.map(([, , code]) => code)).size, forged.length, "one code each");
  const byCode = Object.fromEntries(forged.map(([, body, code]) => [code, body]));
  assert.deepEqual(JSON.parse(byCode.dangling_edge).edges, [[0, 7]]);
  assert.equal(JSON.parse(byCode.wrong_commit).commit, OTHER);
  assert.ok(JSON.parse(byCode.symbol_too_long).nodes[0].symbol.length > 256);
  assert.throws(() => JSON.parse(byCode.bad_syntax));
  for (const c of [HEAD, OTHER]) assert.match(c, /^[0-9a-f]{40}$/);
});

test("the stand-in serves files raw at the head only, and the index from kbl-index only", () => {
  const files = repoFiles();
  const gh = fakeGitHub({ repo: REPO, files, index: new Map([[HEAD, "{}"]]) });
  const at = (path, ref) => gh.answer("GET", `/repos/${REPO}/contents/${path}?ref=${ref}`);
  const read = at("spec/orders.yaml", HEAD);
  assert.equal(read.status, 200);
  assert.match(read.headers["content-type"], /raw/);
  assert.equal(read.body, files["spec/orders.yaml"].text);
  assert.equal(at("spec/orders.yaml", "pr-head").status, 404);
  assert.equal(at("spec/nope.yaml", HEAD).status, 404);
  assert.equal(at(`index/${HEAD}.json`, "kbl-index").body, "{}");
  assert.equal(at(`index/${HEAD}.json`, HEAD).status, 404);
  assert.equal(at(`index/${OTHER}.json`, "kbl-index").status, 404);
  assert.equal(JSON.parse(gh.answer("GET", `/repos/${REPO}/branches/main`).body).commit.sha, HEAD);
});

test("a code is exchanged once, and only with its verifier and the App's secret", () => {
  const gh = fakeGitHub({ repo: REPO, files: {}, token: "ghu_x", secret: "s" });
  const verifier = "v".repeat(43);
  const url = `https://gh/login/oauth/authorize?state=st&code_challenge=${challengeOf(verifier)}&code_challenge_method=S256`;
  const exchange = (code, v, secret = "s") =>
    JSON.parse(
      gh.answer("POST", "/login/oauth/access_token", {}, new URLSearchParams({ code, code_verifier: v, client_secret: secret }).toString()).body,
    );
  assert.equal(gh.authorize(url, "c1").state, "st");
  assert.equal(exchange("c1", "w".repeat(43)).error, "bad_verification_code");
  assert.equal(exchange("c1", verifier).error, "bad_verification_code", "a code is spent by any try");
  gh.authorize(url, "c2");
  assert.equal(exchange("c2", verifier, "wrong").error, "bad_verification_code");
  gh.authorize(url, "c3");
  assert.equal(exchange("c3", verifier).access_token, "ghu_x");
});

test("the git data API moves a branch only by a fast forward, and only for the person's token", () => {
  const gh = fakeGitHub({ repo: REPO, files: {}, token: "ghu_x" });
  const auth = { authorization: "Bearer ghu_x" };
  const post = (path, body, headers = auth) => gh.answer("POST", `/repos/${REPO}${path}`, headers, JSON.stringify(body));
  assert.equal(post("/git/blobs", { content: Buffer.from("hi").toString("base64") }, {}).status, 404);
  assert.equal(JSON.parse(gh.answer("GET", `/repos/${REPO}`).body).permissions.push, false);
  assert.equal(JSON.parse(gh.answer("GET", `/repos/${REPO}`, auth).body).permissions.push, true);
  post("/git/blobs", { content: Buffer.from("hi").toString("base64"), encoding: "base64" });
  assert.deepEqual(gh.state.blobs, ["hi"]);
  const c1 = JSON.parse(post("/git/commits", { parents: [HEAD] }).body).sha;
  assert.equal(post("/git/refs", { ref: "refs/heads/kbl/f/1-a", sha: c1 }).status, 201);
  assert.equal(post("/git/refs", { ref: "refs/heads/kbl/f/1-a", sha: c1 }).status, 422, "a branch already there");
  assert.equal(JSON.parse(gh.answer("GET", `/repos/${REPO}/git/ref/heads/kbl/f/1-a`, auth).body).object.sha, c1);
  const c2 = JSON.parse(post("/git/commits", { parents: [c1] }).body).sha;
  const theirs = gh.push("kbl/f/1-a");
  const patch = (sha) => gh.answer("PATCH", `/repos/${REPO}/git/refs/heads/kbl/f/1-a`, auth, JSON.stringify({ sha, force: false }));
  assert.equal(patch(c2).status, 422, "not on top of their push");
  assert.equal(gh.state.refs.get("heads/kbl/f/1-a"), theirs);
  const c3 = JSON.parse(post("/git/commits", { parents: [theirs] }).body).sha;
  assert.equal(patch(c3).status, 200);
  assert.deepEqual(gh.state.writes.map(([what]) => what), ["create", "move"]);
  const pull = JSON.parse(post("/pulls", { head: "kbl/f/1-a", base: "main", title: "t" }).body);
  assert.match(pull.html_url, /^https:\/\//);
  const open = (head) => JSON.parse(gh.answer("GET", `/repos/${REPO}/pulls?state=open&head=check:${head}`, auth).body);
  assert.equal(open("kbl/f/1-a").length, 1);
  assert.equal(open("kbl/f/2-b").length, 0);
});

test("a scrape is summed over the lines whose labels match", () => {
  const scrape = [
    "# TYPE kbl_tracker_doc_saves_total counter",
    'kbl_tracker_doc_saves_total{team="default",outcome="saved"} 2',
    'kbl_tracker_doc_saves_total{team="other",outcome="saved"} 1',
    'kbl_tracker_doc_saves_total{team="default",outcome="conflict"} 1',
    'kbl_tracker_doc_saves_totally{outcome="saved"} 9',
  ].join("\n");
  assert.equal(scraped(scrape, "kbl_tracker_doc_saves_total", 'outcome="saved"'), 3);
  assert.equal(scraped(scrape, "kbl_tracker_doc_saves_total", 'outcome="saved"', 'team="default"'), 2);
  assert.equal(scraped(scrape, "kbl_tracker_feature_docs"), 0);
});
