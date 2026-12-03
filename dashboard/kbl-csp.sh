#!/bin/sh
# Writes the dashboard's Content-Security-Policy for nginx to include
# (/tmp/kbl-csp.conf). The image runs it at start from /docker-entrypoint.d.
# `--print` writes the policy itself to stdout instead.
#
# The page may connect to its own origin and to:
# - the gateway in the sign-in file's gateway.url (KBL_SIGN_IN_FILE, default
#   /run/kbl/sign-in.json), when there is one;
# - each origin in KBL_GATEWAY_ORIGINS, space separated, such as the gateways
#   view links name;
# - with neither, any wss: gateway and ws: on this machine, the gateways the
#   page itself accepts.
# A value in KBL_GATEWAY_ORIGINS that is not a ws, wss, http or https origin
# stops the container.
set -eu
# Origins are split on spaces and never globbed.
set -f

out=${KBL_CSP_OUT:-/tmp/kbl-csp.conf}
file=${KBL_SIGN_IN_FILE:-/run/kbl/sign-in.json}

is_origin() {
  # CSP has no way to name an IPv6 literal host, so none is taken.
  printf '%s\n' "$1" | grep -Eqx '(wss?|https?)://[A-Za-z0-9.-]+(:[0-9]{1,5})?'
}

origins=''
if [ -r "$file" ]; then
  url=$(tr -d '\r\n' < "$file" | sed -nE 's/.*"gateway"[[:space:]]*:[[:space:]]*\{[^}]*"url"[[:space:]]*:[[:space:]]*"([^"]*)".*/\1/p')
  derived=$(printf '%s\n' "$url" | sed -nE 's,^((wss?|https?)://[^/?#]+).*,\1,p')
  if [ -n "$derived" ] && is_origin "$derived"; then
    origins=$derived
  elif [ -n "$url" ]; then
    echo "kbl-csp: $file: gateway.url is not a ws or wss URL; not allowing it" >&2
  fi
fi
for o in ${KBL_GATEWAY_ORIGINS:-}; do
  if ! is_origin "$o"; then
    echo "kbl-csp: KBL_GATEWAY_ORIGINS: '$o' is not a ws, wss, http or https origin" >&2
    exit 1
  fi
  origins="$origins $o"
done
origins=$(printf '%s' "$origins" | sed -E 's/^ +//')
[ -n "$origins" ] || origins="wss: ws://127.0.0.1:* ws://localhost:*"

policy="default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com; img-src 'self' data:; connect-src 'self' $origins; frame-ancestors 'none'; base-uri 'none'; object-src 'none'"

if [ "${1:-}" = --print ]; then
  printf '%s\n' "$policy"
else
  printf 'add_header Content-Security-Policy "%s" always;\n' "$policy" > "$out"
fi
