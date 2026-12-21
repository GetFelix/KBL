#!/usr/bin/env bash
# The quick start: Felix, felix-gateway, the work tracker, ingest and the dashboard,
# built and run in containers on this machine (or pulled, with KBL_IMAGE_TAG
# set to a release such as v0.7.0). Ingest follows the GitHub repositories in
# KBL_INGEST_REPOS (dev/quickstart-ingest.mjs). See README.md and docs/quick-start.md.
set -euo pipefail
cd "$(dirname "$0")"
export KBL_QUICKSTART=1
# Published images need no build, so only a build from this checkout pulls its bases.
if [[ -z "${KBL_IMAGE_TAG:-}" ]]; then
  ./pull-base-images.sh
fi
./up.sh
node ./open-dashboard.mjs
