// Seeds a Felix for local work: a tenant that trusts idp.mjs and the work
// tracker's own issuer, a namespace, and the broker's credential. Runs and their agents are created later by
// `kbl-tool`, which signs in as `agents-admin`. Safe to run again.
import { createHash } from "node:crypto";
import { chmod, mkdir, writeFile } from "node:fs/promises";

const env = (name, fallback) => process.env[name] || fallback;

const CONTROL_PLANE = env("KBL_FELIX_CONTROL_PLANE", "http://controlplane:8443");
const BOOTSTRAP = env("KBL_FELIX_BOOTSTRAP", "http://controlplane:9095");
const BOOTSTRAP_TOKEN = env("KBL_FELIX_BOOTSTRAP_TOKEN", "dev-bootstrap");
const IDP = env("KBL_IDP", "http://idp:9400");
const STATE = env("KBL_STATE_DIR", "/state");
const TENANT = env("KBL_TENANT", "agents");
const NAMESPACE = env("KBL_NAMESPACE", "default");
// The viewer's OIDC client id, and the audience of every ID token.
const AUDIENCE = "kbl";
// The quick start's tracker issues ID tokens for people who sign in to the
// dashboard (docs/design/sign-in.md). Its issuer is the dashboard's address; the
// control plane reads its keys over the compose network, and only once the first
// token arrives, so the tracker need not be up yet.
const TRACKER_ISSUER = env("KBL_TRACKER_ISSUER", "http://127.0.0.1:8081");
const TRACKER_JWKS = env("KBL_TRACKER_JWKS", "http://tracker:8790/.well-known/jwks.json");

async function request(method, url, { token, headers = {}, body } = {}) {
  const response = await fetch(url, {
    method,
    headers: {
      "content-type": "application/json",
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...headers,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  if (response.status === 409) {
    console.log(`  ${method} ${url}: already exists`);
    return null;
  }
  if (!response.ok) throw new Error(`${method} ${url} -> ${response.status}: ${text}`);
  return text ? JSON.parse(text) : null;
}

const { issuer } = await request("GET", `${IDP}/.well-known/openid-configuration`);
// Felix keys RBAC on sha256(issuer|subject), not on the subject itself.
const principal = (subject, from = issuer) => createHash("sha256").update(`${from}|${subject}`).digest("hex");

async function exchangeFull(subject, body) {
  const { id_token } = await request("GET", `${IDP}/token?sub=${subject}&aud=${AUDIENCE}`);
  const url = `${CONTROL_PLANE}/v1/tenants/${TENANT}/token/exchange`;
  return request("POST", url, { token: id_token, body });
}
const exchange = async (subject, body) => (await exchangeFull(subject, body)).felix_token;

console.log(`bootstrap tenant ${TENANT}`);
await request("POST", `${BOOTSTRAP}/internal/bootstrap/tenants/${TENANT}/initialize`, {
  headers: { "x-felix-bootstrap-token": BOOTSTRAP_TOKEN },
  body: {
    display_name: "Felix Agents",
    idp_issuers: [
      {
        issuer,
        audiences: [AUDIENCE],
        jwks_url: `${IDP}/jwks.json`,
        claim_mappings: { subject_claim: "sub" },
      },
      {
        issuer: TRACKER_ISSUER,
        audiences: [AUDIENCE],
        jwks_url: TRACKER_JWKS,
        claim_mappings: { subject_claim: "sub" },
      },
    ],
    initial_admin_principals: [principal("agents-admin")],
    policies: [
      { subject: "role:broker", object: "cluster:*", action: "node.view" },
      { subject: "role:broker", object: "cluster:*", action: "node.manage" },
      // What the dashboard's gateway asks of a person who signed in: reading the work log.
      { subject: "role:kbl-viewer", object: `stream:${TENANT}/${NAMESPACE}/work.events`, action: "stream.subscribe" },
    ],
    groupings: [
      { user: principal("agents-broker"), role: "role:broker" },
      // The quick start's person, signed in through the tracker. A grant names one
      // issuer, so the stand-in IdP's "me" is not this principal.
      { user: principal("person:me", TRACKER_ISSUER), role: "role:kbl-viewer" },
    ],
  },
});

const admin = await exchange("agents-admin", { audience: "felix-controlplane" });
console.log(`namespace ${NAMESPACE}`);
await request("POST", `${CONTROL_PLANE}/v1/tenants/${TENANT}/namespaces`, {
  token: admin,
  body: { namespace: NAMESPACE, display_name: NAMESPACE },
});

// Teams (and so Settings > Sources) need the organization's namespace, its log and
// its cache, as `kbl-tool org init` makes them. The tracker adopts this stack's
// namespace as the first team when it starts with KBL_ORG_NAMESPACE=kbl.
if (process.env.KBL_SEED_ORG) {
  console.log("organization namespace kbl");
  const orgPath = `${CONTROL_PLANE}/v1/tenants/${TENANT}/namespaces`;
  await request("POST", orgPath, { token: admin, body: { namespace: "kbl", display_name: "kbl" } });
  await request("POST", `${orgPath}/kbl/resources`, {
    token: admin,
    body: {
      streams: [
        {
          stream: "org.events",
          kind: "Stream",
          shards: 1,
          replication_factor: 1,
          retention: { max_age_seconds: null, max_size_bytes: null },
          consistency: "Leader",
          delivery: "AtLeastOnce",
          durable: true,
        },
      ],
      caches: [{ cache: "org.tracker", display_name: "org.tracker", shards: 1, replication_factor: 1, consistency: "Leader" }],
    },
  });
}

// The broker runs as uid 65532 and writes its certificate here too.
await mkdir(STATE, { recursive: true });
await chmod(STATE, 0o777).catch(() => {});
const broker = await exchangeFull("agents-broker", { audience: "felix-controlplane" });
await writeFile(`${STATE}/node.token`, broker.felix_token, { mode: 0o644 });
// The broker renews its own token from this, whatever the stack's token life.
await writeFile(`${STATE}/node.refresh-token`, broker.refresh_token, { mode: 0o644 });
console.log(`wrote node.token to ${STATE}`);

// dev/up.sh waits for this before it calls the stack ready.
await writeFile(`${STATE}/seeded`, "");
