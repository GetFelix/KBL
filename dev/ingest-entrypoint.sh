#!/bin/sh
# The quick start's ingest container (dev/compose.yml mounts this into the
# tracker image, which carries kbl-ingest). Like tracker/entrypoint.sh it starts
# as root only to read the host-owned 0600 files in /state, copies them to
# /run/kbl for the unprivileged user kbl, then runs kbl-ingest as that user.
# dev/quickstart-ingest.mjs writes the files. The worker always runs: with no
# GitHub token from the host it waits for one pasted in Settings > Sources,
# sealed to its key, and says so in its log and on that page.
set -eu
if [ ! -f /state/ingest-quickstart.json ]; then
  echo "kbl-ingest: not started, dev/quickstart-ingest.mjs wrote no config. Run dev/quickstart.sh again."
  exit 0
fi
for f in ingest-quickstart.json ingest-worker.key github-token; do
  [ -f "/state/$f" ] || continue
  install -m 0600 "/state/$f" "/run/kbl/$f"
  chown kbl:kbl "/run/kbl/$f"
done
KBL_INGEST_TOKEN="$(cat /state/ingest-tracker.token)"
export KBL_INGEST_TOKEN
# A secret pasted in the dashboard is opened into a private directory under here.
KBL_INGEST_RUNTIME_DIR=/run/kbl
export KBL_INGEST_RUNTIME_DIR
as_kbl="setpriv --reuid=kbl --regid=kbl --clear-groups --no-new-privs"
# The check reads only: it tests the host's token. Without one there is nothing
# to test until a token is pasted.
if [ -f /run/kbl/github-token ] && ! $as_kbl kbl-ingest check --config /run/kbl/ingest-quickstart.json; then
  echo "kbl-ingest: the check failed (above). Fix the token, then run dev/quickstart.sh again." >&2
  exit 1
fi
exec $as_kbl kbl-ingest --config /run/kbl/ingest-quickstart.json
