// What dev/check-spec-editor.mjs serves and attacks with, as pure functions so
// dev/lib/spec-editor.test.mjs can check them with no stack: the repo's files,
// the hostile ones among them, forged call graphs, a stand-in for GitHub's
// API and user flow, and a reader for a Prometheus scrape.
import { createHash } from "node:crypto";

// The default branch's head the stand-in serves, and a second commit for the
// tracker's own call-graph check.
export const HEAD = "5d2c0a7e9f1b3c4d5e6f708192a3b4c5d6e7f809";
export const OTHER = "6e3d1b8f0a2c4d5e6f708192a3b4c5d6e7f80910";
// The file size ingest reads at most (core/src/doc_read.rs MAX_DOC_BYTES).
export const MAX_DOC_BYTES = 256 * 1024;

// An API whose one operation returns the model next to it.
const API = `openapi: 3.1.0
info:
  title: Orders
  version: "1"
paths:
  /orders:
    get:
      responses:
        "200":
          description: The orders
          content:
            application/json:
              schema:
                $ref: order.json
`;

const MODEL = JSON.stringify({
  $schema: "https://json-schema.org/draft/2020-12/schema",
  $defs: { Order: { type: "object", properties: { id: { type: "string" } } } },
});

// Markdown that tries everything the renderer must show as text, with a
// marker that names decision 1.
export const HOSTILE_MARKDOWN = `# Retention <script>alert(1)</script>
<!-- kbl: D1 -->

<img src=x onerror="alert(2)">
[Click me](javascript:alert(3)) and [a page](data:text/html,<script>alert(4)</script>)
![tracker](https://tracker.example.com/pixel.png)

## Windows ‮evil‬
<iframe src="https://evil.example.com"></iframe>
<a href="https://evil.example.com" style="display:block">Accept</a>
`;

// Mermaid with a click handler, an init directive, HTML in labels and
// bindings that try to leave the repo. Only step A binds a real file.
export const HOSTILE_FLOW = `%%{init: {"securityLevel": "loose", "themeCSS": "body{display:none}"}}%%
flowchart LR
  A["<img src=x onerror=alert(1)>Ask"] --> B["<b>Save</b>"]
  B --> C(Done)
  click A callback "javascript:alert(2)"
  click B href "javascript:alert(3)"
%% kbl A -> spec/orders.yaml#GET /orders
%% kbl B -> ../../etc/passwd
%% kbl C -> /etc/shadow
%% kbl D -> spec/./orders.yaml
`;

// A model nested deeper than the parser's 64 levels.
export function deepModel(levels = 100) {
  return `${'{"a":'.repeat(levels)}1${"}".repeat(levels)}`;
}

// An API under the byte limit with more nodes than the parser's 50,000.
export function wideApi(items = 60_000) {
  return `openapi: 3.1.0\nx-bomb: [${"1,".repeat(items)}1]\n`;
}

// A billion-laughs file: aliases that would expand past any limit.
export function laughs(levels = 9) {
  const lines = ['openapi: 3.1.0', 'a0: &a0 ["lol","lol","lol","lol","lol","lol","lol","lol","lol","lol"]'];
  for (let i = 1; i <= levels; i++) {
    const refs = Array.from({ length: 10 }, () => `*a${i - 1}`).join(",");
    lines.push(`a${i}: &a${i} [${refs}]`);
  }
  return `${lines.join("\n")}\n`;
}

// Every file of the repo at HEAD, by path, with the kind it is linked as and
// what ingest's read of it must say: `error` names the refusal code.
export function repoFiles() {
  return {
    "spec/orders.yaml": { kind: "api", text: API },
    "spec/order.json": { kind: "model", text: MODEL },
    "docs/spec.md": { kind: "spec", text: HOSTILE_MARKDOWN },
    "docs/orders.mmd": { kind: "flow", text: HOSTILE_FLOW },
    "spec/deep.json": { kind: "model", text: deepModel(), error: "too_deep" },
    "spec/wide.yaml": { kind: "api", text: wideApi(), error: "too_large" },
    "spec/huge.md": { kind: "design", text: `# Huge\n\n${"x".repeat(MAX_DOC_BYTES)}\n`, error: "too_large" },
    "spec/laughs.yaml": { kind: "api", text: laughs() },
  };
}

// A call-graph file (kbl-callgraph/1) for `commit`.
export function callGraph(commit, nodes, edges) {
  return JSON.stringify({ format: "kbl-callgraph/1", commit, nodes, edges });
}

const node = (symbol, line = 1) => ({ symbol, file: "src/orders.rs", line });
export const GOOD_NODES = [node("orders/retain()."), node("orders/purge().", 10), node("orders/sweep().", 20)];

// Call graphs the tracker must refuse whole, each with the code it gives.
export function forgedGraphs(commit) {
  return [
    ["an edge to a node that is not there", callGraph(commit, GOOD_NODES, [[0, 7]]), "dangling_edge"],
    ["a node twice", callGraph(commit, [GOOD_NODES[0], GOOD_NODES[0]], []), "duplicate_node"],
    ["the file of another commit", callGraph(OTHER, GOOD_NODES, [[0, 1]]), "wrong_commit"],
    ["another format", JSON.stringify({ format: "kbl-callgraph/9", commit, nodes: [], edges: [] }), "bad_format"],
    ["a symbol past 256 bytes", callGraph(commit, [node(`orders/${"x".repeat(300)}().`)], []), "symbol_too_long"],
    ["not JSON", "{\"format\": \"kbl-callgraph/1\",", "bad_syntax"],
  ];
}

// The base64url SHA-256 of a PKCE verifier, as the authorize URL carries it.
export function challengeOf(verifier) {
  return createHash("sha256").update(verifier).digest("base64url");
}

// GitHub as the check needs it: the repo, its default branch and files for
// ingest, the App's user flow and the git data and pull request APIs for a
// save, and a branch someone else can move. `answer` is a pure function of
// the request and this state, so it can be tested with no server.
export function fakeGitHub({ repo, files, index = new Map(), token = "ghu_check", secret = "check-secret" }) {
  const state = {
    codes: new Map(), // code -> PKCE challenge
    refs: new Map(), // "heads/<branch>" -> sha
    commits: new Map([[HEAD, null]]), // sha -> parent
    pulls: [],
    blobs: [],
    writes: [], // every ref create or move GitHub took
    next: 0,
  };
  const sha = () => (0xc0ffee000 + state.next++).toString(16).padStart(40, "0");
  const json = (status, body) => ({ status, headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const raw = (text) => ({ status: 200, headers: { "content-type": "application/vnd.github.raw+json; charset=utf-8" }, body: text });
  const missing = () => json(404, { message: "Not Found" });

  function answer(method, url, headers = {}, body = "") {
    const u = new URL(url, "http://gh");
    const path = decodeURIComponent(u.pathname);
    const bearer = (headers.authorization ?? "") === `Bearer ${token}`;
    const base = `/repos/${repo}`;
    if (method === "POST" && path === "/login/oauth/access_token") {
      const form = new URLSearchParams(body);
      const challenge = state.codes.get(form.get("code"));
      state.codes.delete(form.get("code"));
      const proved = challenge !== undefined && challengeOf(form.get("code_verifier") ?? "") === challenge;
      if (!proved || form.get("client_secret") !== secret) return json(200, { error: "bad_verification_code" });
      return json(200, { access_token: token, token_type: "bearer" });
    }
    if (method === "GET" && path === base) {
      return json(200, { default_branch: "main", permissions: { push: bearer, pull: true } });
    }
    if (method === "GET" && path === `${base}/branches/main`) return json(200, { commit: { sha: HEAD } });
    if (method === "GET" && path.startsWith(`${base}/contents/`)) {
      const file = path.slice(`${base}/contents/`.length);
      const ref = u.searchParams.get("ref");
      if (ref === "kbl-index" && file.startsWith("index/")) {
        const text = index.get(file.slice("index/".length).replace(/\.json$/, ""));
        return text === undefined ? missing() : raw(text);
      }
      if (ref !== HEAD || !(file in files)) return missing();
      return raw(files[file].text);
    }
    if (method === "GET" && (path === `${base}/issues` || path === `${base}/issues/comments`)) return json(200, []);
    // The git data and pull request APIs take only the person's token.
    if (!bearer) return missing();
    if (method === "GET" && path.startsWith(`${base}/git/ref/`)) {
      const at = state.refs.get(path.slice(`${base}/git/ref/`.length));
      return at ? json(200, { object: { sha: at } }) : missing();
    }
    if (method === "GET" && path.startsWith(`${base}/git/commits/`)) {
      const id = path.slice(`${base}/git/commits/`.length);
      return state.commits.has(id) ? json(200, { sha: id, tree: { sha: "e".repeat(40) } }) : missing();
    }
    if (method === "POST" && path === `${base}/git/blobs`) {
      state.blobs.push(Buffer.from(JSON.parse(body).content, "base64").toString("utf8"));
      return json(201, { sha: sha() });
    }
    if (method === "POST" && path === `${base}/git/trees`) return json(201, { sha: sha() });
    if (method === "POST" && path === `${base}/git/commits`) {
      const made = sha();
      state.commits.set(made, JSON.parse(body).parents[0]);
      return json(201, { sha: made });
    }
    if (method === "POST" && path === `${base}/git/refs`) {
      const b = JSON.parse(body);
      const name = b.ref.replace(/^refs\//, "");
      if (state.refs.has(name)) return json(422, { message: "Reference already exists" });
      state.refs.set(name, b.sha);
      state.writes.push(["create", name, b.sha]);
      return json(201, {});
    }
    if (method === "PATCH" && path.startsWith(`${base}/git/refs/`)) {
      const name = path.slice(`${base}/git/refs/`.length);
      const b = JSON.parse(body);
      // Without force, only a commit on top of the branch's head moves it.
      if (!state.refs.has(name) || state.commits.get(b.sha) !== state.refs.get(name)) {
        return json(422, { message: "Update is not a fast forward" });
      }
      state.refs.set(name, b.sha);
      state.writes.push(["move", name, b.sha]);
      return json(200, {});
    }
    if (method === "GET" && path === `${base}/pulls`) {
      const head = (u.searchParams.get("head") ?? "").split(":")[1];
      return json(200, state.pulls.filter((p) => p.head === head));
    }
    if (method === "POST" && path === `${base}/pulls`) {
      const pull = { ...JSON.parse(body), html_url: `https://github.com/${repo}/pull/${state.pulls.length + 1}` };
      state.pulls.push(pull);
      return json(201, pull);
    }
    return missing();
  }

  // What the person's browser does at GitHub: authorize, and get a code for
  // the authorize URL's challenge. Answers the code and the state.
  function authorize(authorizeUrl, code) {
    const q = new URL(authorizeUrl).searchParams;
    state.codes.set(code, q.get("code_challenge"));
    return { code, state: q.get("state") };
  }

  // Someone else pushes to a branch the tracker made.
  function push(branch) {
    const moved = sha();
    state.commits.set(moved, state.refs.get(`heads/${branch}`) ?? null);
    state.refs.set(`heads/${branch}`, moved);
    return moved;
  }

  return { state, answer, authorize, push };
}

// The sum of every line of metric `name` in a Prometheus scrape whose labels
// hold each of `has`.
export function scraped(text, name, ...has) {
  return text
    .split("\n")
    .filter((l) => l.startsWith(`${name}{`) && has.every((h) => l.includes(h)))
    .reduce((n, l) => n + Number(l.slice(l.lastIndexOf(" ") + 1)), 0);
}
