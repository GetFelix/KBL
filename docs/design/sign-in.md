# Sign-in: the tracker as KBL's login broker and identity issuer

People reach the dashboard today with two credentials they copy by hand: a view
link that carries an ID token for felix-gateway, and a person token from the
tracker's token file, pasted into "Sign in to act". Neither is a sign-in, both
are long-lived, and the quick start prints both. Issues
[#119](https://github.com/GetFelix/KBL/issues/119) (OIDC, SAML and SCIM sign-in),
[#316](https://github.com/GetFelix/KBL/issues/316) (self-hosting with a real
IdP), [#354](https://github.com/GetFelix/KBL/issues/354) (Sources 14: vendor IdP
sign-in, [sources.md](sources.md)), [#40](https://github.com/GetFelix/KBL/issues/40)
and [#28](https://github.com/GetFelix/KBL/issues/28) (agent identities without an
outside issuer) all need an identity issuer KBL controls.

This page is the design. Each section says what this change builds and what is
left for the next slices.

## Decisions

1. **OIDC now.** Microsoft Entra ID and Keycloak through one generic OIDC
   provider, GitHub through OAuth2 (it is not an OIDC provider for people).
   SAML only through the IdP's own bridging (Entra, Keycloak and Okta all speak
   OIDC to KBL whatever they federate behind). SCIM later.
2. **People are matched by email.** The tracker reads the email from a claim
   (`email` by default, configurable per provider), requires it to be verified,
   and looks it up in the token file's `emails` map. An email that maps to no
   person is refused with a message that says so. Nobody is created on sign-in.
3. **The tracker is the broker and the issuer.** It runs the code flow with the
   IdP server side, then issues its own short-lived signed JWTs. The browser
   never holds an IdP token, and the gateway and Felix trust one issuer however
   many IdPs are configured.
4. **One issuer for KBL.** The same keys and JWKS serve the dashboard's session
   tokens, the ID tokens felix-gateway exchanges at the Felix control plane, and
   per-agent ID tokens for `kbl-mcp` (the route is built; wiring `kbl-mcp` and
   the Felix grants is the next slice).
5. **Static tokens stay** for agents, ingest workers and scripts. Pasting a
   person token in the dashboard stays as a fallback, shown only when the
   sign-in file allows it (`allow_token_paste`), or always when sign-in is not
   configured at all. `allow_token_paste: false` only hides the paste box: a
   static person token from the token file still works on every route, from
   the dashboard or anywhere else. To stop them, take the people's tokens out
   of the token file. The view link keeps working.

## How felix-gateway decides who someone is

Checked in felix-gateway 0.9.0 (`crates/felix-gateway/src/access.rs`,
`ControlPlane::exchange`) and the control plane
(`services/felix-controlplane-service/src/auth/oidc.rs`, `idp_registry.rs`):

- The gateway does **not** validate the ID token itself. `GATEWAY_OIDC_ISSUER`,
  `GATEWAY_OIDC_CLIENT_ID` and `GATEWAY_OIDC_SCOPES` are only what `GET /oidc`
  tells a browser to sign in with.
- On `join` it posts the ID token as a bearer to the control plane's
  `POST /v1/tenants/{tenant}/token/exchange`, asking for exactly the scope
  file's permissions. A 401 there is the browser's `signed_out`, a 403 is
  `forbidden`. After the join the gateway renews its Felix token itself, so the
  ID token only has to be valid at the moment of a join.
- The control plane accepts a token whose `iss` is one of the tenant's
  `idp_issuers`, signed with `ES256` or `RS256` (EdDSA is not accepted, so the
  tracker signs with ES256), with a key from that issuer's `jwks_url` (a JWKS
  key must be RSA or EC and carry a `kid`), `aud` in the issuer's `audiences`,
  and `exp` and `iat` present (`iat` not in the future beyond the clock skew).
  The subject comes from `claim_mappings.subject_claim`. Plain-HTTP and
  private-address JWKS URLs need `FELIX_CONTROLPLANE_OIDC_ALLOW_INSECURE_HTTP`,
  which the dev stack sets. The JWKS is fetched when a token is first checked,
  not when the issuer is registered.
- Felix keys RBAC on `sha256(issuer|subject)`.

So "the gateway trusts the tracker" means: **the tenant's `idp_issuers` lists
the tracker's issuer** with `jwks_url` pointing at the tracker, and the person's
principal `sha256(tracker issuer|person:<key>)` holds the scope's role.
`GATEWAY_OIDC_ISSUER` is set to the tracker too, but only so `/oidc` tells the
truth. The dev stack's seed does both (`dev/seed.mjs`).

## Flow

```mermaid
sequenceDiagram
  autonumber
  participant B as Browser (dashboard)
  participant T as Tracker /v1/auth
  participant I as IdP (Entra, Keycloak, GitHub, dev IdP)
  participant G as felix-gateway
  participant C as Felix control plane
  B->>T: GET /v1/auth/providers
  T-->>B: providers, gateway URL and room, whether paste is allowed
  B->>T: GET /v1/auth/login/{provider}?return=/path
  Note over T: new state, nonce, PKCE verifier (S256), sealed with the return path<br/>and a 10 min expiry into the login cookie; nothing kept on the tracker
  T-->>B: 302 to the IdP's authorize endpoint, Set-Cookie kbl_login (HttpOnly, Lax, Path=/v1/auth/callback)
  B->>I: sign in
  I-->>B: 302 /v1/auth/callback/{provider}?code&state
  B->>T: GET /v1/auth/callback/{provider} (kbl_login cookie)
  Note over T: open the login cookie, check its state, provider and age,<br/>and claim the state (refused if already claimed)
  T->>I: POST token endpoint: code, PKCE verifier, exact redirect URI, client secret
  I-->>T: ID token (OIDC) or access token (GitHub)
  Note over T: OIDC: verify the ID token with the IdP's JWKS: alg, kid, iss, aud, azp, exp, iat, nonce<br/>GitHub: GET /user/emails, take the primary verified email
  Note over T: email verified, domain allowed, email maps to a person in the token file
  T-->>B: 302 to return path, Set-Cookie kbl_refresh (HttpOnly, SameSite=Strict, Secure on https, Path=/v1/auth)
  B->>T: POST /v1/auth/refresh (cookie, x-kbl-auth header)
  T-->>B: access_token (aud kbl-tracker), id_token (aud = gateway client id), expires_in, person, new refresh cookie
  B->>T: /v1/work/... with Authorization: Bearer access_token
  B->>G: join with id_token
  G->>C: token exchange (bearer id_token)
  C->>T: GET /.well-known/jwks.json (cached)
  C-->>G: Felix token narrowed to the scope
  Note over B: about a minute before expiry: POST /v1/auth/refresh again
  B->>T: POST /v1/auth/logout (cookie, x-kbl-auth header): session ends, cookie cleared
```

## Tokens

All tracker-issued tokens are compact JWS, `alg: ES256`, with `kid` naming the
key, `typ: JWT`, and these claims:

| Token | `iss` | `sub` | `aud` | Life | Other claims | Used by |
|---|---|---|---|---|---|---|
| Access token | the issuer | `person:<key>` | `kbl-tracker` | `access_ttl_secs`, default 900 | `iat`, `exp`, `jti`, `sid`, `email` | The tracker's routes, as a bearer token where a person token is taken |
| Gateway ID token | the issuer | `person:<key>` | the gateway client id (`gateway.client_id`, `kbl` in the dev stack) | same | `iat`, `exp`, `jti`, `sid`, `name` | felix-gateway's `join`, exchanged at the Felix control plane |
| Agent ID token | the issuer | `agent:<team>/<name>`, `worker:<team>/<name>` | `agent_audience` (the tenant's audience) | 300 s | `iat`, `exp`, `jti`, `team` | `kbl-mcp`'s Felix renewal |
| Refresh token | none | none | none | `refresh_ttl_secs`, default 12 h, absolute | none | Only the `kbl_refresh` cookie: 256 random bits, kept as its SHA-256 |

- **An audience per use.** The access token is refused at the Felix control
  plane (its audience is not one of the tenant's), and the gateway ID token is
  refused by the tracker (its audience is not `kbl-tracker`). A token taken from
  one place cannot be replayed at the other. The original plan named one token
  with both audiences; two tokens cost one more signature per refresh and close
  that replay.
- **Subjects are typed.** `person:`, `agent:` and `worker:` prefixes keep a
  person and an agent of the same name apart, in KBL and in Felix principals.
- **Keys.** One P-256 key signs (`signing_key_file`, PKCS#8 PEM, mode 600 or 400
  like every secret file, checked at start). `previous_key_files` keeps old keys
  in the JWKS so tokens they signed stay valid until they expire; rotation is:
  add the new key file, move the old one to `previous_key_files`, restart, and
  drop it after `access_ttl_secs` plus the control plane's JWKS cache time
  (one hour by default). `kid` is the key's RFC 7638 thumbprint, so it is stable
  across restarts and never chosen by hand. The dev stack generates a key into
  `dev/state` (`dev/quickstart-tokens.sh`); `generate_key: true` lets a local
  tracker generate a missing one. A KMS or HSM key is a later slice: signing is
  one call (`Keys::sign`), so it can move behind a trait.
- **The refresh cookie, not storage.** The refresh token is the only long-lived
  secret, and it lives in an `HttpOnly` cookie scoped to `/v1/auth` with
  `SameSite=Strict` and `Secure` whenever the public URL is https. Script on the
  page cannot read it, other sites cannot send it, and it never reaches the
  work routes. The access and gateway tokens live in the page's memory only;
  a reload gets new ones from the cookie. This needs the dashboard and the
  tracker on one origin, which they are (the dashboard's proxy serves `/v1/` and
  `/.well-known/`). A token in `sessionStorage` would survive the tab but be
  readable by any script injected into the page; the cookie is not. `Secure` is
  left off only for an `http://` public URL, which the tracker allows on
  loopback only.
- **Rotation and reuse.** Each refresh swaps the refresh token for a new one.
  For 5 seconds after that, the one before it still works and gets the
  current one back, so a second tab refreshing at the same moment, or a
  browser retrying after a lost response, keeps the session. Presenting it
  later ends the session (a stolen cookie used after its owner refreshed, or
  the other way round). Each refresh token is derived from the one before it
  with a key the tracker draws at start, which is how a retry can get the
  current cookie back while the tracker keeps only hashes.

## Sessions

- A session is created at a successful callback and holds: person, email,
  provider, the refresh token's hash, the previous hash, created and expiry
  times. Kept in memory: a tracker restart ends every session (a person signs
  in again, which the IdP usually completes without a prompt). Several tracker
  replicas need sticky sessions or a shared store (later).
- **Ends on logout**: `POST /v1/auth/logout` removes it; access tokens carry
  `sid`, and every use checks the session is still there, so a logged-out
  access token stops at once, not at `exp`.
- **Ends when the person is removed**: every use of an access token checks
  that its session is live, and the tracker then acts as the person only in
  the teams whose token file still names them. Every refresh also checks that
  their email still maps to them, so an email change takes effect at the next
  refresh, within `access_ttl_secs`. The token file is read at start, so a
  removal takes effect with the restart that loads it, which also drops
  sessions.
- **Bounded**: starting a login stores nothing (see below). The used set of
  states is capped at 16,384 and pruned as its logins expire; at the cap the
  entry closest to expiry goes, so a fresh login is never refused. At most
  10,000 sessions (the oldest is ended when full),
  16 per person (the oldest of theirs is ended). An app login's one-time codes
  wait at most 60 seconds, 1,024 at most (the one closest to expiry goes), and
  only a finished IdP sign-in adds one. Bodies of the auth routes are empty or
  tiny.
- **From the desktop and phone apps**: the same sessions, started in the
  system browser and traded for tokens with a one-time code and PKCE, with the
  refresh token in the body of `POST /v1/auth/app/token`, `/app/refresh` and
  `/app/logout` instead of a cookie ([native-sign-in.md](native-sign-in.md)).

### Why starting a login keeps no state

`GET /v1/auth/login/{provider}` needs no credentials, and a page anywhere can
make a browser call it with an `<img>` tag. If each call kept an entry on the
tracker, a table with any cap could be filled faster than its entries expire,
and every real sign-in would then be refused. So the tracker keeps nothing:
the provider, state, nonce, PKCE verifier, return path and expiry go into the
`kbl_login` cookie, sealed with AES-256-GCM. The browser cannot read the
verifier or nonce, and any change to the cookie makes it fail to open.

The callback still checks everything a table of logins would:

- **Bound to the browser**: the state in the callback must equal the one
  sealed in that browser's cookie. Another browser has no such cookie.
- **No mix-up**: the provider in the callback must be the one sealed in.
- **10 minutes**: the sealed expiry.
- **Single use**: every callback answer clears the cookie, and the callback
  claims the state in a used set before it sends the code to the IdP, so of
  two callbacks with the same login only one reaches the IdP. The claim is
  given back only when the IdP refuses the code, which costs a caller a
  round trip to the IdP and leaves nothing behind. A failure after the IdP
  traded the code (no ID token in its answer, a JWKS that cannot be fetched,
  GitHub's `/user/emails` failing, a check on the token) keeps the state
  used until the login would have expired.

The used set is in memory. After a restart it is empty, and within a
login's 10 minutes only the IdP's single-use code stops a replay of its
callback: OIDC requires a code to be used once, and GitHub answers
`bad_verification_code` to a second use. PKCE ties the code to the
verifier sealed in this browser's cookie, so a replay also needs that
cookie. The same holds for a state evicted at the cap.

The cookie key is derived from the signing key with HKDF, one per signing key.
The current key seals; it and every key in `previous_key_files` can open, so
rotating the signing key also rotates the cookie key, and a login started
just before a rotation still finishes. Logins started under a key that is
then dropped fail with `state`, and the person starts again.

## Configuration

`KBL_SIGN_IN_FILE` (`--sign-in-file`) names a JSON file. Unset, the tracker has
no sign-in routes and works as before.

```json
{
  "public_url": "https://kbl.example.com",
  "signing_key_file": "/run/kbl/sign-in-key.pem",
  "previous_key_files": [],
  "access_ttl_secs": 900,
  "refresh_ttl_secs": 43200,
  "allow_token_paste": false,
  "gateway": { "url": "wss://kbl.example.com/gateway/ws", "room": "kbl", "client_id": "kbl" },
  "providers": [
    {
      "name": "entra",
      "label": "Microsoft",
      "kind": "oidc",
      "issuer": "https://login.microsoftonline.com/<tenant-id>/v2.0",
      "client_id": "<application id>",
      "client_secret_file": "/run/kbl/entra-secret",
      "email_claim": "email",
      "email_verified_claim": "xms_edov",
      "allowed_domains": ["example.com"]
    },
    { "name": "github", "label": "GitHub", "kind": "github",
      "client_id": "<OAuth app id>", "client_secret_file": "/run/kbl/github-secret" }
  ]
}
```

- `public_url` is where browsers reach the dashboard and the tracker's `/v1` and
  `/.well-known`. It is also the issuer (`issuer` overrides it) and the base of
  every redirect URI: `{public_url}/v1/auth/callback/{name}`, registered at the
  IdP exactly. `http://` is accepted only for a loopback host.
- `gateway` is what the dashboard connects to after sign-in, so no view link is
  needed; `client_id` is the gateway ID token's audience and must be one of the
  tenant's `audiences` for the tracker issuer.
- A provider's `issuer` is the `iss` its ID tokens carry; discovery is
  `{issuer}/.well-known/openid-configuration`. `backchannel_url` replaces the
  issuer's origin for the tracker's own calls (discovery, token, JWKS) when the
  tracker reaches the IdP at another address than browsers do (the dev stack:
  browsers use `127.0.0.1:9400`, the tracker `idp:9400`). Plain HTTP to a
  non-loopback IdP needs `allow_insecure_http: true` (dev only).
- `email_verified_claim` (default `email_verified`) must be `true` in the ID
  token. Setting it to `null` trusts the IdP's email as is, and is accepted only
  with `allowed_domains` set, for an IdP that only issues addresses in domains
  it owns.
- People's emails are in the token file, next to `people`:
  `"emails": {"gabriel": "gabriel@example.com"}` (a string or a list). Each
  email names one person; matching ignores case.
- Client secrets are files (`client_secret_file`), mode 600 or 400, as the
  token file is. They are sent with `client_secret_post`.

## Providers

### Microsoft Entra ID (OIDC)

1. App registrations, New registration, single tenant. Redirect URI: platform
   *Web*, `{public_url}/v1/auth/callback/entra`.
2. Certificates & secrets: a client secret into `client_secret_file`.
3. Token configuration: add the optional claims `email` and `xms_edov` to the
   ID token. `xms_edov` is true when the email's domain is verified by the
   tenant; use it as `email_verified_claim`. Entra does not send
   `email_verified`.
4. `issuer`: `https://login.microsoftonline.com/<tenant-id>/v2.0`. Never the
   `common` or `organizations` endpoint: their `iss` differs per tenant, and a
   single-tenant issuer is what keeps other tenants out.
5. Alternative: `email_claim: "preferred_username"`, `email_verified_claim:
   null` and `allowed_domains` set to the tenant's verified domains.

### Keycloak (OIDC)

1. Clients, Create client, OpenID Connect, client authentication on (a
   confidential client), standard flow only. Valid redirect URIs:
   `{public_url}/v1/auth/callback/keycloak` (exact, no wildcard).
2. Advanced: PKCE method S256.
3. Credentials: the client secret into `client_secret_file`.
4. `issuer`: `https://<host>/realms/<realm>`. Keycloak sends `email` and
   `email_verified` with the `email` scope, which the tracker asks for.
   Users whose email is not verified are refused; turn on "Verify email" in the
   realm or set it per user.

### GitHub (OAuth2)

GitHub's OAuth apps issue no ID token, so `kind: "github"` takes another path:
the tracker exchanges the code with the client secret at
`https://github.com/login/oauth/access_token` (PKCE S256 included), then calls
`GET https://api.github.com/user/emails` and takes the **primary, verified**
address. Scope `user:email`. The access token is used for that one call and
dropped. `web_url` and `api_url` override the hosts for GitHub Enterprise
Server. Register an OAuth app with the callback
`{public_url}/v1/auth/callback/github`.

### The dev stack's stand-in (OIDC)

`dev/idp.mjs` signs anyone in and now puts `email` (`<name>@example.com`) and
`email_verified: true` in its ID tokens. `dev/sign-in.json` configures it as the
provider `dev`, with `backchannel_url` set to its compose address. The quick
start's person `me` has the email `me@example.com`.

## KBL's single identity issuer

The tracker's issuer is meant to be the only issuer KBL needs, for Felix as
well as the dashboard:

| Who | Token | Felix principal | Status |
|---|---|---|---|
| A person in the dashboard | Gateway ID token, `sub` `person:<key>` | `sha256(issuer|person:<key>)` | Built |
| An agent of the token file or `agent add` | Agent ID token, `sub` `agent:<team>/<name>` | `sha256(issuer|agent:<team>/<name>)` | Route built; `kbl-mcp` and grants next |
| A delegated worker | Agent ID token, `sub` `worker:<team>/<name>` | its own principal, dies with the worker | Route built; `kbl-mcp` and grants next |
| The tracker itself | An outside ID token, as today (`KBL_ID_TOKEN` or the dev IdP) | unchanged | Kept outside, see below |

### Registering the issuer with Felix

The tenant's `idp_issuers` gets one entry for the tracker:

```json
{ "issuer": "<public_url>", "audiences": ["kbl"],
  "jwks_url": "<tracker as the control plane reaches it>/.well-known/jwks.json",
  "claim_mappings": { "subject_claim": "sub" } }
```

`audiences` lists the gateway client id (and, next slice, the agent audience),
never `kbl-tracker`, so an access token is no Felix credential. With Felix's
newer `max_token_lifetime_seconds`, set it to the access TTL. The quick start's
seed registers it before the tracker runs: the control plane fetches the JWKS
only when the first token arrives, so the order does not matter. The seed also
gives `person:me`'s principal a role with `stream.subscribe` on the team's
`work.events`, which is all the dashboard's gateway scope asks for. Outside the
dev stack, an admin grants the team's viewer role to
`sha256(<issuer>|person:<key>)`; having `kbl-tool member add` do it is the next
slice.

### Agent ID tokens

1. **Built.** `POST /v1/auth/agent-token`, authenticated by the agent's or worker's own
   tracker token, answers `{id_token, expires_in}` for `agent:<team>/<name>` or
   `worker:<team>/<name>` with `aud` = `agent_audience` and a 300 s life. A
   worker's token is refused as soon as the worker is stopped or finishes
   (the same check `Teams::who` already makes), so its ID tokens stop within
   five minutes, and the Felix token it renewed stops at its own expiry.
2. **Next.** `kbl-mcp` gets `KBL_FELIX_ID_TOKEN_FROM_TRACKER=1`: it asks the route with
   the tracker token it already holds whenever it renews, instead of reading a
   file or running a command. `KBL_FELIX_ID_TOKEN_COMMAND` can do the same with
   `curl` meanwhile:

   ```sh
   KBL_FELIX_ID_TOKEN_COMMAND='curl -fsS -X POST -H "authorization: Bearer $KBL_TRACKER_TOKEN" "$KBL_TRACKER_URL/v1/auth/agent-token" | jq -r .id_token'
   ```

   The tenant's tracker issuer entry must then list `agent_audience` too.
3. **Next.** `kbl-tool run` grants the run's roles to the agent principals
   `sha256(issuer|agent:<team>/<name>)` instead of a shared `agents-admin`
   identity, which closes #40 and #28 and the per-agent part of #316.
4. **Built.** The tracker refuses `agent_audience` equal to `kbl-tracker` or the gateway
   client id, so the three uses stay apart.

### The tracker's own Felix identity stays outside

The tracker could mint its own Felix ID token, but it keeps an outside one:

- **Bootstrap order.** The tracker needs Felix (its leases and logs) before it
  serves HTTP, and the control plane would need the tracker's JWKS to accept a
  self-issued token: a tracker that cannot reach Felix could never start.
- **Blast radius.** The tracker's principal holds wide rights (it is the writer
  of `work.events` and assigns roles). If its identity came from the signing
  key, a stolen key would be all of that. Kept outside, a stolen key reaches
  only what tracker-issued principals were explicitly granted: dashboard
  viewers and, later, agents in their runs.

### What a stolen signing key can do, and what limits it

The key can mint a token for any `sub` under the tracker's issuer.

- **Storage**: a file, mode 600 or 400, checked at start, readable only by the
  tracker's user (the container copies it as `kbl` from a root-owned mount, as
  it does the token file). A KMS or HSM is a later slice.
- **Only explicit grants**: Felix gives a tracker-issued principal nothing by
  default. Every role is granted to a named `sha256(issuer|subject)`.
- **No reach into other issuers**: principals hash the issuer, so a person who
  signs in to Felix through the corporate IdP directly, or `agents-admin` from
  the dev IdP, cannot be minted with the tracker's key.
- **Short lives and an audience per use** limit what a leaked token (not key)
  does: 15 minutes, one audience each.
- **Rotation**: `kid` per key and `previous_key_files`; to cut a stolen key off,
  replace it and leave it out of `previous_key_files`: tokens it signed then
  fail at once at the tracker, and at the control plane after its JWKS cache
  (an hour by default, or a restart).

## Threats

The rows are in [threat-model.md](../threat-model.md#sign-in-routes). In short:

| Attack | Check |
|---|---|
| Login CSRF: the victim's browser finishes the attacker's login | `state` is sealed into the login cookie set at `/login`, and must match at the callback; see [deployment risks](#deployment-risks) for cookies planted from a sibling host |
| Replay a callback, or its code | Each callback clears the login cookie; the state is claimed before the code goes to the IdP, so a second callback with it is refused until it expires; the IdP refuses a second use of a code, which also covers a restart; PKCE ties the code to the verifier sealed in the cookie |
| Token substitution or an ID token from another client | `nonce` from the login cookie must match; `iss`, `aud`, `azp`, `exp`, `iat` checked; only ES256 and RS256, key type must match `alg` |
| An open redirect through `return` | Only a path on the dashboard's own origin: starts with one `/`, no `//`, no `\`, no control characters; anything else becomes `/` |
| Redirect URI swap | Built from `public_url` and the provider name only, sent identically to the authorize and token endpoints |
| An unverified or foreign email | `email_verified` (or the configured claim) must be true; GitHub's primary address must be verified; `allowed_domains` |
| CSRF on refresh and logout | `SameSite=Strict` cookie, the `x-kbl-auth` header (a cross-site form cannot set it; CORS preflight is never answered), and the `Origin`, when sent, must be the public URL's |
| A token in a URL or a log | Tokens travel in bodies, headers and cookies only; errors redirect with a fixed code; no token, code or email is logged |
| Fill memory, or refuse every sign-in by flooding `/login` | Starting a login stores nothing; a claimed state is given back when the IdP refuses its code; the used set is capped and evicts, never refuses; caps on sessions |
| Hang logins on a down IdP | A failed discovery is remembered for 30 s, and only one fetch runs at a time |
| A tampered or foreign JWT used as a person token | Signature by a current or previous key, `iss`, `aud` `kbl-tracker`, `exp`, and a live `sid` for a person still in the token file |

## Deployment risks

- **Cookies planted from a sibling host.** The cookies are host-only, but a
  host such as `blog.example.com` can set a cookie with `Domain=example.com`,
  which the browser then also sends to `kbl.example.com`. Whoever controls a
  sibling host can plant their own login cookie and send a person through the
  callback with their own code, signing that person in as themselves, or
  plant a refresh cookie to the same end. Serve the dashboard from a host
  whose parent domain only you control, or from a domain of its own. The
  `__Host-` cookie prefix would block this, but it requires `Path=/`, and the
  cookies are scoped to `/v1/auth` and `/v1/auth/callback` so that they never
  reach the work routes or the gateway.
- **A GitHub address outliving the job.** A GitHub account belongs to the
  person, and its verified primary email stays verified after they leave, so GitHub sign-in proves only that the person once controlled
  that address. Prefer the corporate IdP, which disables the account when
  they leave. With GitHub, or as a backstop, take the person out of the token
  file and restart the tracker, which ends their sessions. The gateway ID
  token they already hold lasts up to `access_ttl_secs` (15 minutes by
  default), and a gateway connection already joined lasts until it closes,
  because the gateway renews its own Felix token after the join.

## Dashboard

- On load it asks `GET /v1/auth/providers`. If sign-in is configured and the
  address carries no view link, it tries `POST /v1/auth/refresh`; a session
  gives it the person, an access token, a gateway ID token and the gateway URL
  and room, so it connects with no link and no paste.
- With no session it shows **Sign in** with one button per provider. Each is a
  plain link to `/v1/auth/login/{name}?return=<this page>`.
- About a minute before the tokens expire it refreshes; a failure to refresh
  shows the Sign in screen again. Reconnecting to the gateway always uses the
  newest ID token.
- The sidebar names who is signed in and has **Sign out**, which calls
  `/v1/auth/logout` and drops the tokens from memory.
- The page is served with a Content-Security-Policy: scripts, styles and
  fonts from its own origin only, connections to its own
  origin, the sign-in file's gateway and any listed gateways only, and no
  framing
  ([deploy](../deploy.md#the-dashboard-and-its-gateway)).
- The view link and person token paste still work. Paste sits under
  "Advanced" in the sign-in dialog, shown only when `allow_token_paste` is true
  or sign-in is not configured.

## Built in this change

- The tracker: the sign-in file, keys and JWKS, the generic OIDC provider
  (Entra, Keycloak, the dev IdP), GitHub OAuth2, the auth routes, sessions, and
  access tokens accepted wherever a person token is, and the agent ID-token
  route.
- The dashboard: the Sign in screen, silent renewal, Sign out, and connection
  to the gateway from the sign-in.
- The quick start: one printed URL; Sign in through the stand-in as `me` works
  end to end, with the tracker registered as an issuer in the tenant.

## Deferred

| What | Why or next step |
|---|---|
| Native SAML | Through the IdP's OIDC bridge (Entra, Keycloak, Okta) |
| SCIM provisioning | People come from the token file; SCIM would write `person_added` and `emails` instead |
| Group to team mapping | A `groups` claim mapped to teams and roles; needs roles ([#120](https://github.com/GetFelix/KBL/issues/120)) |
| People on `org.events` | `person_added` has no email; sign-in matches token-file people only. Add an optional `email` to `person_added` |
| `kbl-mcp` asking for agent ID tokens, and grants for agent principals | Steps 2 and 3 under "Agent ID tokens" above |
| `kbl-tool member add` granting the tracker-issued principal | Today the seed (dev) or an admin grants it |
| Sessions across restarts and replicas | A shared store keyed by session id |
| KMS or HSM signing | Behind `Keys::sign` |
| Sign-on in the desktop and phone apps | The tracker's routes are built ([native-sign-in.md](native-sign-in.md)); the app's loopback listener, `kbl://` handling and keychain are next |
| Back-channel logout and IdP session checks | A removed IdP account keeps its KBL session until the refresh token's absolute expiry (12 h) unless the person is also taken out of the token file |
