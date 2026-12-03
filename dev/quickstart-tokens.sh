#!/usr/bin/env bash
# Writes the tracker's token file for the quick start: one person ("me", who
# signs in as me@example.com), agents agent1 to agent8 and one ingest worker, each
# with a random token. Mode 0600, as the tracker requires. Also the sign-in
# settings, which send people through the stand-in IdP (dev/idp.mjs). All of it
# lives only in dev/state, which up.sh recreates.
set -euo pipefail
cd "$(dirname "$0")"
umask 077
token() { head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
{
  printf '{"people":{"%s":"me"},"agents":{' "$(token)"
  for n in 1 2 3 4 5 6 7 8; do
    [[ $n -gt 1 ]] && printf ','
    printf '"%s":"agent%s"' "$(token)" "$n"
  done
  printf '},"ingest":{"%s":"ingest"},"emails":{"me":"me@example.com"}}\n' "$(token)"
} > state/tracker-tokens.json
chmod 600 state/tracker-tokens.json

# The tracker signs people in through the stand-in IdP and issues their tokens
# (docs/design/sign-in.md). It makes its signing key at start.
mkdir -p state/sign-in
cat > state/sign-in/sign-in.json <<'JSON'
{
  "public_url": "http://127.0.0.1:8081",
  "signing_key_file": "signing-key.pem",
  "generate_key": true,
  "allow_token_paste": true,
  "gateway": { "url": "ws://127.0.0.1:8788/ws", "room": "kbl", "client_id": "kbl" },
  "agent_audience": "kbl-agents",
  "providers": [
    {
      "name": "dev",
      "label": "the development IdP",
      "kind": "oidc",
      "issuer": "http://127.0.0.1:9400",
      "backchannel_url": "http://idp:9400",
      "allow_insecure_http": true,
      "client_id": "kbl",
      "client_secret_file": "client-secret"
    }
  ]
}
JSON
# The stand-in IdP checks PKCE, not a client secret; the tracker still needs one.
token > state/sign-in/client-secret
chmod 600 state/sign-in/sign-in.json state/sign-in/client-secret
