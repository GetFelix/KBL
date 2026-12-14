#!/usr/bin/env bash
# A durable local KBL installation for everyday use, beside the disposable
# quick start (dev/quickstart.sh). Its files live outside the checkout, in
# $KBL_LOCAL_HOME/<name> (default ~/.local/share/kbl/<name>): a copy of the
# stack's compose files and scripts, its state, and pinned images. The control
# plane keeps its metadata on a volume (dev/local.yml), and stop and start never
# remove a volume.
#
#   dev/local.sh init  [--name N] [--tag vX.Y.Z | --build]   create it once, then start it
#   dev/local.sh start [--name N]                             start it again on its own data
#   dev/local.sh stop  [--name N]                             stop it, keeping everything
#   dev/local.sh status [--name N]                            containers, team and log position
#   dev/local.sh reset --name N                               delete it, after typing its name
#
# init pins the published images of --tag (default: this checkout's version), or
# with --build the tracker and dashboard built from this checkout now. It shares
# the quick start's host ports, so only one of the two runs at a time.
set -euo pipefail

checkout="$(cd "$(dirname "$0")" && pwd)"
home_root="${KBL_LOCAL_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/kbl}"
cmd="${1:-}"
[[ $# -gt 0 ]] && shift
name=default
named=""
tag=""
build=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --name) name="${2:?--name needs a value}"; named=1; shift 2 ;;
    --tag) tag="${2:?--tag needs a value}"; shift 2 ;;
    --build) build=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
if [[ ! "$name" =~ ^[a-z0-9][a-z0-9-]{0,30}$ ]]; then
  echo "--name must be 1 to 31 lowercase letters, digits or dashes" >&2
  exit 2
fi
dir="$home_root/$name"
stack="$dir/stack"
project="kbl-$name"

# The engine and compose command, from the installation's own copy of compose.sh.
compose_for() {
  KBL_QUICKSTART=1
  # shellcheck source=/dev/null
  source "$stack/compose.sh"
  compose+=(-f "$stack/local.yml" -p "$project" --env-file "$stack/.env")
}

engine_cmd() {
  case "${compose[0]}" in
    docker) echo docker ;;
    podman) echo podman ;;
  esac
}

volumes_of() {
  "$(engine_cmd)" volume ls --format '{{.Name}}' | grep -E "^${project}_" || true
}

# Something else (the quick start, another installation) holds the stack's ports.
ports_taken() {
  local p
  for p in 8443 8080 8787 8788 8790 8081 9400; do
    if (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null; then echo "$p"; return 0; fi
  done
  return 1
}

wait_ready() {
  local state="$stack/state" tries=450
  for _ in $(seq 1 "$tries"); do
    if [[ -f "$state/seeded" && -f "$state/finalized" ]] \
      && curl -fsS http://127.0.0.1:8080/ready >/dev/null 2>&1 \
      && curl -fsS http://127.0.0.1:8790/healthz >/dev/null 2>&1 \
      && curl -fsS http://127.0.0.1:8081/ >/dev/null 2>&1; then
      return 0
    fi
    sleep 2
  done
  echo "the installation did not come up; dev/local.sh status --name $name shows its containers" >&2
  "${compose[@]}" ps --all >&2
  return 1
}

# The team, its log format, and how far the tracker has replayed the log.
report() {
  local me
  me="$(node -e 'const t=require(process.argv[1]);console.log(Object.keys(t.people)[0])' "$stack/state/tracker-tokens.json")"
  echo "installation $name ($dir)"
  curl -fsS -H "authorization: Bearer $me" http://127.0.0.1:8790/v1/me 2>/dev/null \
    | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const m=JSON.parse(s);for(const t of m.teams??[])console.log(`  team:           ${t.name??t.team??t.id} (log format ${t.log_format}, this build writes ${m.current_format})`)})' \
    || echo "  team:           the tracker did not answer /v1/me"
  local metrics
  metrics="$(curl -fsS http://127.0.0.1:9790/metrics 2>/dev/null || true)"
  grep -E '^kbl_tracker_(fold_applied|stream_tip)_offset' <<<"$metrics" | sed 's/^/  /' \
    || echo "  log position:   not published yet"
  echo "  dashboard:      http://127.0.0.1:8081 (sign in as me)"
  echo "  stop:           dev/local.sh stop --name $name"
}

case "$cmd" in
  init)
    if [[ -e "$dir" ]]; then
      if [[ -f "$dir/install.json" ]]; then
        echo "installation $name already exists at $dir; use dev/local.sh start --name $name" >&2
      else
        echo "$dir exists but holds no finished installation (no install.json); dev/local.sh reset --name $name removes it" >&2
      fi
      exit 1
    fi
    if [[ -n "$tag" && -n "$build" ]]; then
      echo "--tag and --build are exclusive" >&2
      exit 2
    fi
    mkdir -p "$stack/state" "$stack/lib"
    # A copy, so editing or checking out another branch here does not change it.
    cp "$checkout"/{compose.yml,compose.sh,local.yml,seed.mjs,idp.mjs,finalize.mjs,scope.toml,scope-work.toml} "$stack/"
    cp "$checkout"/{ingest-entrypoint.sh,quickstart-tokens.sh,quickstart-ingest.mjs,open-dashboard.mjs} "$stack/"
    cp "$checkout/lib/ingest-rule.mjs" "$stack/lib/"
    compose_for
    leftover="$(volumes_of)"
    if [[ -n "$leftover" ]]; then
      echo "volumes of a removed installation $name are still there:" >&2
      echo "$leftover" >&2
      echo "dev/local.sh reset --name $name deletes them" >&2
      rm -rf "$dir"
      exit 1
    fi
    if taken="$(ports_taken)"; then
      echo "port $taken is in use: stop the quick start (dev/down.sh) or the running installation first" >&2
      rm -rf "$dir"
      exit 1
    fi
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$checkout/../Cargo.toml" | head -n1)"
    commit="$(git -C "$checkout" rev-parse --short HEAD)"
    if [[ -n "$build" ]]; then
      echo "building the tracker and dashboard from this checkout ($commit)"
      (cd "$checkout" && KBL_QUICKSTART=1 && source ./compose.sh && "${compose[@]}" build tracker dashboard)
      tracker_image="localhost/kbl-local-tracker:$commit"
      dashboard_image="localhost/kbl-local-dashboard:$commit"
      "$(engine_cmd)" tag kbl-tracker "$tracker_image"
      "$(engine_cmd)" tag kbl-dashboard "$dashboard_image"
      pinned="build of $commit"
    else
      tag="${tag:-v$version}"
      tracker_image="ghcr.io/getfelix/kbl-tracker:${tag#v}"
      dashboard_image="ghcr.io/getfelix/kbl-dashboard:${tag#v}"
      pinned="$tag"
    fi
    secret() { head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
    umask 077
    cat >"$stack/.env" <<EOF
KBL_QUICKSTART=1
KBL_TRACKER_IMAGE=$tracker_image
KBL_DASHBOARD_IMAGE=$dashboard_image
KBL_RAFT_PEER_TOKEN=$(secret)
KBL_BOOTSTRAP_TOKEN=$(secret)
EOF
    (cd "$stack" && ./quickstart-tokens.sh)
    # The tracker's sign-in key, made once so a recreated container keeps people signed in.
    node -e 'const {generateKeyPairSync}=require("node:crypto");process.stdout.write(generateKeyPairSync("ec",{namedCurve:"P-256"}).privateKey.export({type:"pkcs8",format:"pem"}))' \
      >"$stack/state/sign-in/signing-key.pem"
    chmod 600 "$stack/state/sign-in/signing-key.pem"
    (cd "$stack" && node ./quickstart-ingest.mjs)
    if [[ -z "$build" ]]; then
      "${compose[@]}" pull tracker dashboard
    fi
    echo "starting installation $name ($pinned)"
    if ! "${compose[@]}" up --detach --no-build; then
      "${compose[@]}" logs >&2
      exit 1
    fi
    wait_ready
    (cd "$stack" && node ./quickstart-ingest.mjs --seed)
    printf '{"name":"%s","created":"%s","images":"%s","checkout":"%s"}\n' \
      "$name" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$pinned" "$commit" >"$dir/install.json"
    report
    ;;
  start)
    if [[ ! -f "$dir/install.json" ]]; then
      if [[ -e "$dir" ]]; then
        echo "$dir holds no finished installation (no install.json); dev/local.sh reset --name $name removes it" >&2
      else
        echo "no installation $name; dev/local.sh init --name $name creates one" >&2
      fi
      exit 1
    fi
    compose_for
    if ! "${compose[@]}" ps --services --status running 2>/dev/null | grep -qx controlplane; then
      if taken="$(ports_taken)"; then
        echo "port $taken is in use: stop the quick start (dev/down.sh) or the running installation first" >&2
        exit 1
      fi
    fi
    # The seed and finalize steps run again; both are safe to repeat.
    rm -f "$stack/state/seeded" "$stack/state/finalized"
    "${compose[@]}" up --detach --no-build
    wait_ready
    report
    ;;
  stop)
    [[ -f "$dir/install.json" ]] || { echo "no installation $name" >&2; exit 1; }
    compose_for
    "${compose[@]}" stop
    echo "installation $name stopped; its data is kept. dev/local.sh start --name $name starts it again."
    ;;
  status)
    [[ -f "$dir/install.json" ]] || { echo "no installation $name" >&2; exit 1; }
    compose_for
    cat "$dir/install.json"
    "${compose[@]}" ps --all
    if curl -fsS http://127.0.0.1:8790/healthz >/dev/null 2>&1; then report; fi
    ;;
  reset)
    if [[ -z "$named" ]]; then
      echo "reset needs --name, even for the default installation" >&2
      exit 2
    fi
    [[ -t 0 ]] || { echo "reset asks for confirmation on a terminal" >&2; exit 1; }
    echo "This deletes installation $name: its work log, control plane, tokens and $dir."
    read -r -p "Type the installation's name to delete it: " answer
    [[ "$answer" == "$name" ]] || { echo "not deleted" >&2; exit 1; }
    if [[ -f "$stack/compose.sh" && -f "$stack/.env" ]]; then
      compose_for
      "${compose[@]}" down --volumes --remove-orphans
    else
      # A partial installation: no compose files to stop it with, only volumes to remove.
      KBL_QUICKSTART=1 source "$checkout/compose.sh"
      for v in $(volumes_of); do "$(engine_cmd)" volume rm "$v"; done
    fi
    rm -rf "$dir"
    echo "installation $name deleted"
    ;;
  *)
    sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
