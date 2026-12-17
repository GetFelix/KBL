#!/usr/bin/env bash
# Pull the images the tracker and dashboard Dockerfiles build FROM before the
# quick start builds them. A build resolves each FROM against its registry and
# stops at the first 429 Too Many Requests; with the image already local it
# does not ask. A few tries with a growing wait get past a registry that is
# limiting for a while.
set -euo pipefail
cd "$(dirname "$0")"
source ./compose.sh

# A FROM that names a build stage or an ARG is not a registry image.
mapfile -t images < <(
  sed -n 's/^FROM[[:space:]]\{1,\}\([^[:space:]]\{1,\}\).*/\1/p' ../tracker/Dockerfile ../dashboard/Dockerfile |
    grep -v '\$' | grep '/' | sort -u
)
for image in "${images[@]}"; do
  # A pinned FROM names a tag and a digest; pull by the digest alone, which every
  # engine takes and which is what the build resolves.
  if [[ "$image" == *@* ]]; then
    name="${image%@*}"
    [[ "${name##*/}" == *:* ]] && name="${name%:*}"
    image="$name@${image#*@}"
  fi
  pulled=false
  for wait in 15 30 60 0; do
    if "$engine" pull --quiet "$image" >/dev/null; then
      pulled=true
      break
    fi
    [[ "$wait" == 0 ]] && break
    echo "pulling $image failed; trying again in ${wait}s" >&2
    sleep "$wait"
  done
  if [[ "$pulled" != true ]]; then
    echo "could not pull $image; see the registry error above" >&2
    exit 1
  fi
done
