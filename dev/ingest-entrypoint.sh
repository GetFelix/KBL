#!/bin/sh
# The quick start's ingest container (dev/compose.yml mounts this into the
# tracker image, which carries kbl-ingest). Like tracker/entrypoint.sh it starts
# as root only to read the host-owned 0600 files in /state, copies them to
# /run/kbl for the unprivileged user kbl, then runs kbl-ingest as that user.
# dev/quickstart-ingest.mjs writes the files; without them there is nothing to
# follow, so it exits 0 and the stack runs without ingest.
set -eu
if [ ! -f /state/ingest-quickstart.json ]; then
  echo "kbl-ingest: not started, no repositories to follow. Set KBL_INGEST_REPOS=OWNER/NAME and give a GitHub token (GITHUB_TOKEN or gh auth login), then run dev/quickstart.sh again."
  exit 0
fi
for f in ingest-quickstart.json github-token; do
  install -m 0600 "/state/$f" "/run/kbl/$f"
  chown kbl:kbl "/run/kbl/$f"
done
KBL_INGEST_TOKEN="$(cat /state/ingest-tracker.token)"
export KBL_INGEST_TOKEN
as_kbl="setpriv --reuid=kbl --regid=kbl --clear-groups --no-new-privs"
# The check reads only: it tests the token and lists what the first poll takes.
if ! $as_kbl kbl-ingest check --config /run/kbl/ingest-quickstart.json; then
  echo "kbl-ingest: the check failed (above). Fix KBL_INGEST_REPOS or the token, then run dev/quickstart.sh again." >&2
  exit 1
fi
exec $as_kbl kbl-ingest --config /run/kbl/ingest-quickstart.json
