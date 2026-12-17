// Checks the quick start stack the way its README uses it: the tracker answers,
// the dashboard serves its page and every script and wasm file the page loads,
// and forwards /v1, then the README's own commands run as written: they add an
// item as a person and write an .mcp.json, and kbl-mcp started from that file
// claims the item. The optional ingest step runs against a stand-in GitHub,
// since CI has no real repository or token.
//
//   KBL_QUICKSTART=1 dev/up.sh && cargo build --release -p kbl-mcp -p kbl-ingest && node dev/check-quickstart.mjs
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { readFileSync, statSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { agent, check, createRunWhenReady, giveUpAfter, killAll } from "./lib/stack.mjs";

giveUpAfter(240, "the quick start check");

const TRACKER = "http://127.0.0.1:8790";
const DASHBOARD = "http://127.0.0.1:8081";
const tokens = JSON.parse(readFileSync(new URL("./state/tracker-tokens.json", import.meta.url), "utf8"));
const me = Object.keys(tokens.people)[0];
const repo = fileURLToPath(new URL("..", import.meta.url));

// The fenced bash blocks of README.md's Quick start section that touch `marker`,
// minus lines that start an interactive program, run from the repository root.
function readmeBlock(marker) {
  const readme = readFileSync(new URL("../README.md", import.meta.url), "utf8");
  const section = readme.split("\n## Quick start")[1]?.split("\n## ")[0] ?? "";
  const block = [...section.matchAll(/```bash\n([\s\S]*?)```/g)].map((m) => m[1]).find((b) => b.includes(marker));
  check(block, `the README quick start has a command block with ${marker}`);
  return block.split("\n").filter((l) => !l.trim().startsWith("claude ")).join("\n");
}
const runReadme = (marker) => execFileSync("bash", ["-eo", "pipefail", "-c", readmeBlock(marker)], { cwd: repo, encoding: "utf8" });

const get = (url, token) => fetch(url, token ? { headers: { authorization: `Bearer ${token}` } } : {});

try {
  check((await get(`${TRACKER}/healthz`)).ok, "the tracker answers /healthz");
  check((await get(`${TRACKER}/v1/me`)).status === 401, "the tracker refuses a call with no token");
  const mine = await get(`${TRACKER}/v1/me`, me);
  check(mine.ok, "the tracker knows the person token");
  const { teams, current_format } = await mine.json();
  check(
    teams.every((t) => t.log_format === current_format),
    `a fresh stack's work log starts at the current format (${current_format}), so supervise_start needs no format_raised`,
  );
  const page = await get(`${DASHBOARD}/`);
  const html = await page.text();
  check(page.ok && html.includes("<html"), "the dashboard serves its page");
  // The page is useless if its script or wasm does not load, so fetch what it references.
  const refs = [...html.matchAll(/<(?:script|link)\b[^>]*?(?:src|href)="([^"]+)"/g)]
    .map((m) => new URL(m[1], `${DASHBOARD}/`))
    .filter((u) => u.origin === DASHBOARD && /\.(js|mjs|css|wasm)$/.test(u.pathname));
  check(refs.some((u) => /\.m?js$/.test(u.pathname)), "the dashboard page references a script");
  const seen = new Set();
  for (const url of refs) {
    if (seen.has(url.href)) continue;
    seen.add(url.href);
    const asset = await get(url.href);
    const body = Buffer.from(await asset.arrayBuffer());
    check(asset.ok && body.length > 0, `the dashboard serves ${url.pathname}`);
    // The app's script names its hashed wasm file and also wasm-bindgen's unhashed default,
    // which it never asks for, so one of the names must load as wasm.
    if (/\.m?js$/.test(url.pathname)) {
      const named = [...body.toString("utf8").matchAll(/["'`]([\w./-]+\.wasm)["'`]/g)].map(([, ref]) => new URL(ref, url));
      if (named.length) {
        let served = null;
        for (const wasm of named) {
          const w = await get(wasm.href);
          const bytes = Buffer.from(await w.arrayBuffer());
          if (w.ok && bytes.subarray(0, 4).equals(Buffer.from([0, 0x61, 0x73, 0x6d]))) served = wasm;
        }
        check(served, `the dashboard serves the wasm ${url.pathname} loads (${named.map((u) => u.pathname).join(" or ")})`);
      }
    }
  }
  check((await get(`${DASHBOARD}/v1/me`, me)).ok, "the dashboard forwards /v1 to the tracker");
  check((await get("http://127.0.0.1:8788/oidc")).ok, "the dashboard's gateway answers");

  // The dashboard's own join: the scope field and stream must match what the page sends.
  const joinRoom = (token) =>
    new Promise((resolve, reject) => {
      const ws = new WebSocket("ws://127.0.0.1:8788/ws");
      setTimeout(() => reject(new Error("no answer from the dashboard's gateway")), 15000).unref();
      ws.onopen = () => ws.send(JSON.stringify({ type: "join", protocol: 1, features: ["read"], room: "kbl", token }));
      ws.onmessage = (e) => { resolve(JSON.parse(e.data)); ws.close(); };
    });
  const { id_token } = await (await fetch("http://127.0.0.1:9400/token?sub=agents-admin&aud=kbl")).json();
  check((await joinRoom(id_token)).type === "hello", "the dashboard's gateway lets the page join with a view link");

  // Sign-in as the page does it (docs/design/sign-in.md): the tracker sends the
  // browser to the stand-in IdP, which signs in "me", and back; the refresh
  // cookie then buys the page a tracker token and a gateway ID token.
  const offer = await (await get(`${DASHBOARD}/v1/auth/providers`)).json();
  check(offer.providers.some((p) => p.name === "dev"), "the tracker offers the stand-in IdP");
  const cookieOf = (res, name) => res.headers.getSetCookie().map((c) => c.split(";")[0]).find((c) => c.startsWith(`${name}=`));
  const login = await fetch(`${DASHBOARD}/v1/auth/login/dev?return=${encodeURIComponent("/?view=inbox")}`, { redirect: "manual" });
  const toIdp = new URL(login.headers.get("location"));
  check(login.status === 302 && toIdp.origin === "http://127.0.0.1:9400", "sign-in starts at the IdP");
  toIdp.searchParams.set("sub", "me");
  const fromIdp = await fetch(toIdp, { redirect: "manual" });
  const callback = await fetch(fromIdp.headers.get("location"), { redirect: "manual", headers: { cookie: cookieOf(login, "kbl_login") } });
  check(callback.headers.get("location")?.replace(DASHBOARD, "") === "/?view=inbox", "the callback returns to the page the person started on");
  const refreshCookie = cookieOf(callback, "kbl_refresh");
  check(refreshCookie, "the callback sets the refresh cookie");
  const session = await (
    await fetch(`${DASHBOARD}/v1/auth/refresh`, { method: "POST", headers: { cookie: refreshCookie, "x-kbl-auth": "1", origin: DASHBOARD } })
  ).json();
  check(session.person === "me" && session.gateway?.room === "kbl", "the refresh answers as me, with the gateway");
  check((await get(`${DASHBOARD}/v1/me`, session.access_token)).ok, "the tracker takes its own session token");
  check((await joinRoom(session.id_token)).type === "hello", "the dashboard's gateway takes the tracker's ID token through Felix");

  // Settings > Sources, as the person who signed in through the stand-in IdP: the
  // session must have a team, and the role Sources needs. Before the ingest step
  // below: its file-managed worker holds the team's sources closed for an hour.
  const asMe = async (method, path, body) => {
    const res = await fetch(`${DASHBOARD}${path}`, {
      method,
      headers: { authorization: `Bearer ${session.access_token}`, ...(body ? { "content-type": "application/json" } : {}) },
      body: body ? JSON.stringify(body) : undefined,
    });
    return { status: res.status, body: await res.json().catch(() => ({})) };
  };
  const mine2 = await asMe("GET", "/v1/me");
  check(mine2.body.teams?.length > 0, `the signed-in person is in a team (got ${JSON.stringify(mine2.body)})`);
  check(mine2.body.org_admin === true, "the signed-in person is an org admin, which Sources needs");
  const base = `/v1/teams/${encodeURIComponent(mine2.body.teams[0].team)}`;
  const listed = await asMe("GET", `${base}/sources?limit=50`);
  check(listed.status === 200, `the signed-in person lists sources (${listed.status} ${JSON.stringify(listed.body)})`);
  const connection = { name: "quickstart-check", vendor: "github", group: "quickstart-check", pool: "quickstart-check", secret: "none" };
  const made = await asMe("POST", `${base}/connections`, connection);
  check(made.status === 200, `the signed-in person adds a connection (${made.status} ${JSON.stringify(made.body)})`);
  const source = "github:check/quickstart-sources";
  const added = await asMe("POST", `${base}/sources`, {
    connection: connection.name,
    sources: [{ source, level: "read", rules: [{ name: "bugs", repo: "check/quickstart-sources", mode: "propose", labels_all: ["bug"] }] }],
  });
  check(added.status === 200, `the signed-in person adds a source (${added.status} ${JSON.stringify(added.body)})`);
  const after2 = await asMe("GET", `${base}/sources?limit=50`);
  check(JSON.stringify(after2.body).includes(source), "the added source is listed");
  const resumed = await asMe("POST", `${base}/sources/resume`, { sources: [source] });
  check(resumed.status === 200, `the source resumes (${resumed.status})`);
  const ingestToken = Object.keys(tokens.ingest)[0];
  const config = await (await get(`${TRACKER}/v1/ingest/config?group=${connection.group}`, ingestToken)).json();
  check(config.connection?.sources?.includes(source), `the ingest worker's config lists the source (${JSON.stringify(config.connection)})`);
  const removed = await asMe("POST", `${base}/sources/remove`, { sources: [source] });
  check(removed.status === 200, `the source is removed again (${removed.status} ${JSON.stringify(removed.body)})`);
  check((await asMe("DELETE", `${base}/connections/${connection.name}`)).status === 200, "the connection is removed again");

  // A run's streams are made in the stack's namespace while the tracker has teams on.
  await createRunWhenReady("quickstart", "quick start check");

  // README step 2 and step 3, as written.
  runReadme("tracker-tokens.json");
  const item = "demo-1";
  const mcpFile = fileURLToPath(new URL("../.mcp.json", import.meta.url));
  runReadme("dev/connect.mjs");
  check((statSync(mcpFile).mode & 0o777) === 0o600, "the generated config is mode 600");
  const server = JSON.parse(readFileSync(mcpFile, "utf8")).mcpServers;
  const { command, env } = Object.values(server)[0];
  check(!env.KBL_FELIX_TOKEN && env.KBL_FELIX_ID_TOKEN_FILE && env.KBL_FELIX_CONTROL_PLANE, "the generated config renews from an ID token");
  check((statSync(env.KBL_FELIX_ID_TOKEN_FILE).mode & 0o777) === 0o600, "the ID token file is mode 600");
  const who = await agent("", env.KBL_RUN, env.KBL_AGENT, env, command);
  const reply = await who.tool("work_next", { wait_seconds: 10 });
  check(reply.claimed && reply.item.id === item, "kbl-mcp from the generated config claimed the item");
  await who.tool("work_complete", { item });

  // README step 4: ingest, with the check first, against a stand-in GitHub.
  const ghRepo = `check/quickstart-${Date.now().toString(36)}`;
  const issue = JSON.parse(readFileSync(new URL("../ingest/fixtures/issue.json", import.meta.url), "utf8"));
  issue.url = `https://api.github.com/repos/${ghRepo}/issues/812`;
  issue.repository_url = `https://api.github.com/repos/${ghRepo}`;
  const github = createServer((req, res) => {
    const path = new URL(req.url, "http://gh").pathname;
    const empty = path.endsWith("/comments") || path.endsWith("/blocked_by") || path.endsWith("/sub_issues");
    const body = req.method !== "GET" ? null : path === "/user" ? { login: "octocat" } : path === `/repos/${ghRepo}` ? { permissions: { pull: true } } : path === `/repos/${ghRepo}/issues` ? [issue] : path.endsWith("/issues/812") ? issue : empty ? [] : null;
    res.writeHead(body ? 200 : 404, { "content-type": "application/json" });
    res.end(JSON.stringify(body ?? { message: "Not Found" }));
  });
  await new Promise((resolve) => github.listen(0, "127.0.0.1", resolve));
  const ingest = (extra) =>
    new Promise((resolve) => {
      const child = spawn("node", ["dev/ingest.mjs", "--repo", ghRepo, "--github-api", `http://127.0.0.1:${github.address().port}`, ...extra], {
        cwd: repo,
        env: { ...process.env, GITHUB_TOKEN: "unused" },
        stdio: ["ignore", "inherit", "inherit"],
      });
      child.on("exit", resolve);
    });
  check((await ingest(["--check-only"])) === 0, "kbl-ingest check passes against the quick start tracker");
  check((await ingest(["--once"])) === 0, "kbl-ingest imports once into the quick start tracker");
  // Async so the stand-in GitHub on this event loop keeps answering.
  const after = JSON.parse(
    await new Promise((resolve, reject) => {
      const child = spawn(join(repo, "target/release/kbl-ingest"), ["check", "--config", join(repo, "dev/state/ingest.json"), "--json"], {
        env: { ...process.env, GITHUB_TOKEN: "unused", KBL_INGEST_TOKEN: Object.keys(tokens.ingest)[0] },
        stdio: ["ignore", "pipe", "inherit"],
      });
      let out = "";
      child.stdout.on("data", (d) => (out += d));
      child.on("error", reject);
      child.on("exit", (code) => (code === 0 ? resolve(out) : reject(new Error(`kbl-ingest check exited ${code}`))));
    }),
  );
  check(after.rules[0].already_imported === 1, "the issue is a root in the tracker");
  github.close();

  // Once a worker with rules in its file has asked for config, the team's sources cannot be
  // added through the routes for an hour; the dashboard says so from this refusal.
  // A worker with rules in its file says so when it asks for its config; the hold it leaves
  // is what the dashboard's config_conflict message is about. `dev/ingest.mjs` has no group,
  // so it never asks, and does not hold the team.
  const asked = await get(`${TRACKER}/v1/ingest/config?group=check-file&managed=file`, Object.keys(tokens.ingest)[0]);
  check(asked.ok, `a file-managed worker's config call is answered (${asked.status})`);
  const conflict = await asMe("POST", `${base}/sources`, { connection: "quickstart-check", sources: [{ source: "github:check/other", level: "read", rules: [{ name: "bugs", repo: "check/other", mode: "propose", labels_all: ["bug"] }] }] });
  check(conflict.status === 409 && conflict.body.why === "config_conflict", `a team with a file-managed worker refuses a new source with config_conflict (${conflict.status} ${JSON.stringify(conflict.body)})`);
} finally {
  rmSync(fileURLToPath(new URL("../.mcp.json", import.meta.url)), { force: true });
  killAll();
}
