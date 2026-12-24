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
#   dev/local.sh upgrade [--name N] (--tag vX.Y.Z | --build) [--drain S] [--hand-off]
#   dev/local.sh rollback [--name N]                          back to the build before the last upgrade
#
# init pins the published images of --tag (default: this checkout's version), or
# with --build the tracker and dashboard built from this checkout now. Images of
# another Felix release line than this checkout's stack are refused. It shares
# the quick start's host ports, so only one of the two runs at a time.
#
# upgrade pauses new claims and waits up to --drain seconds (default 300) for
# agents to finish what they hold; --hand-off goes on with items still held,
# which the new tracker hands back to their agents. It records the running build
# and log format in history.jsonl, stops the tracker, backs up work.events to
# backups/ with kbl-tool ($KBL_TOOL, else on the PATH), then starts the new pins.
# rollback first checks that the earlier build reads the log's format, and
# refuses if not: going back then means restoring a backup, which discards the
# work written since, so it is left to you (docs/upgrades.md).
set -euo pipefail

checkout="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib/felix-line.sh
source "$checkout/lib/felix-line.sh"
home_root="${KBL_LOCAL_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/kbl}"
cmd="${1:-}"
[[ $# -gt 0 ]] && shift
name=default
named=""
tag=""
build=""
drain=300
hand_off=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --name) name="${2:?--name needs a value}"; named=1; shift 2 ;;
    --tag) tag="${2:?--tag needs a value}"; shift 2 ;;
    --build) build=1; shift ;;
    --drain) drain="${2:?--drain needs seconds}"; shift 2 ;;
    --hand-off) hand_off=1; shift ;;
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

# The first person's token, which the tracker's person routes take.
person_token() {
  node -e 'const t=require(process.argv[1]);console.log(Object.keys(t.people)[0])' "$stack/state/tracker-tokens.json"
}

# "<log format> <format this build writes>": the highest of the teams' logs.
formats() {
  curl -fsS -H "authorization: Bearer $(person_token)" http://127.0.0.1:8790/v1/me \
    | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const m=JSON.parse(s);const f=Math.max(0,...(m.teams??[]).map(t=>t.log_format??0));console.log(`${f} ${m.current_format}`)})'
}

pin_of() { sed -n "s/^$1=//p" "$stack/.env"; }

# Appends one line to history.jsonl: what ran, what it writes, and the backup.
remember() {
  local event="$1" log_format="$2" writes="$3" backup="${4:-}"
  node -e 'const [e,t,d,l,w,b]=process.argv.slice(1);console.log(JSON.stringify({at:new Date().toISOString(),event:e,tracker:t,dashboard:d,log_format:+l,writes_format:+w,...(b?{backup:b}:{})}))' \
    "$event" "$(pin_of KBL_TRACKER_IMAGE)" "$(pin_of KBL_DASHBOARD_IMAGE)" "$log_format" "$writes" "$backup" >>"$dir/history.jsonl"
}

# Writes work.events to backups/ and prints the file's path. The tracker is stopped.
backup() {
  local tool="${KBL_TOOL:-$(command -v kbl-tool || true)}" file
  [[ -x "$tool" ]] || { echo "kbl-tool is needed for the backup: put it on the PATH or set KBL_TOOL" >&2; return 1; }
  mkdir -p "$dir/backups"
  file="$dir/backups/work-$(date -u +%Y%m%dT%H%M%SZ)-format$1.backup"
  KBL_FELIX_CA_FILE="$stack/state/broker-cert.pem" "$tool" work export "$file" >&2
  echo "$file"
}

# Pins the tracker and dashboard images and starts them.
switch_to() {
  local tracker_image="$1" dashboard_image="$2"
  sed -i.bak -e "s|^KBL_TRACKER_IMAGE=.*|KBL_TRACKER_IMAGE=$tracker_image|" \
    -e "s|^KBL_DASHBOARD_IMAGE=.*|KBL_DASHBOARD_IMAGE=$dashboard_image|" "$stack/.env"
  rm -f "$stack/.env.bak"
  rm -f "$stack/state/seeded" "$stack/state/finalized"
  "${compose[@]}" up --detach --no-build
  wait_ready
}

# Pauses new claims and waits for the held items to finish. Returns 1, with
# claims taken again, if items are still held and --hand-off was not given.
drain_claims() {
  local me answer held=0 until=$((SECONDS + drain))
  me="$(person_token)"
  answer="$(curl -sS -w '\n%{http_code}' -X POST -H "authorization: Bearer $me" -H 'content-type: application/json' \
    -d '{"paused": true, "reason": "upgrading the installation"}' http://127.0.0.1:8790/v1/work/claims/pause)"
  if [[ "${answer##*$'\n'}" != 200 ]]; then
    if [[ -n "$hand_off" ]]; then
      echo "the running tracker cannot pause claims (an older build); going on with --hand-off"
      return 0
    fi
    echo "the running tracker cannot pause claims (an older build); upgrade with --hand-off: items held now are handed back to their agents by the new tracker" >&2
    return 1
  fi
  for (( ; ; )); do
    held="$(node -e 'console.log(JSON.parse(process.argv[1]).held)' "${answer%$'\n'*}")"
    [[ "$held" == 0 ]] && { echo "claims paused; no item is held"; return 0; }
    (( SECONDS >= until )) && break
    echo "claims paused; waiting for $held held item(s) to finish"
    sleep 5
    answer="$(curl -sS -w '\n%{http_code}' -X POST -H "authorization: Bearer $me" -H 'content-type: application/json' \
      -d '{"paused": true, "reason": "upgrading the installation"}' http://127.0.0.1:8790/v1/work/claims/pause)"
  done
  if [[ -n "$hand_off" ]]; then
    echo "$held item(s) still held after ${drain}s; handing them off to the new tracker"
    return 0
  fi
  curl -fsS -o /dev/null -X POST -H "authorization: Bearer $me" -H 'content-type: application/json' \
    -d '{"paused": false}' http://127.0.0.1:8790/v1/work/claims/pause || true
  echo "$held item(s) still held after ${drain}s, so nothing changed and claims are taken again; wait longer (--drain) or hand them off (--hand-off)" >&2
  return 1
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
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$checkout/../Cargo.toml" | head -n1)"
    if [[ -z "$build" ]]; then
      # Checked before anything is created: the copied stack keeps this checkout's Felix.
      want="$(tag_felix_line "${tag:-v$version}" "$checkout/compose.yml")"
      have="$(felix_line "$checkout/compose.yml")"
      if [[ "$want" != "$have" ]]; then
        echo "the KBL ${tag:-v$version} images need Felix $want and this checkout's stack is Felix $have, so nothing was created. Use dev/local.sh init --build, or run it from a checkout of ${tag:-v$version}." >&2
        exit 1
      fi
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
      for image in "$tracker_image" "$dashboard_image"; do
        "$(engine_cmd)" image inspect "$image" >/dev/null 2>&1 || "$(engine_cmd)" pull "$image"
      done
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
    read -r log_format writes <<<"$(formats)"
    remember init "$log_format" "$writes"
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
  upgrade)
    [[ -f "$dir/install.json" ]] || { echo "no installation $name" >&2; exit 1; }
    if [[ -n "$tag" && -n "$build" ]] || [[ -z "$tag" && -z "$build" ]]; then
      echo "upgrade needs one of --tag vX.Y.Z or --build" >&2
      exit 2
    fi
    [[ "$drain" =~ ^[0-9]+$ ]] || { echo "--drain takes whole seconds" >&2; exit 2; }
    # upgrade keeps the installation's Felix, and a client refuses a broker of
    # another release line, so the new tracker would never start.
    have="$(felix_line "$stack/compose.yml")"
    if [[ -n "$build" ]]; then
      target="this checkout"
      want="$(felix_line "$checkout/compose.yml")"
    else
      target="KBL $tag"
      want="$(tag_felix_line "$tag" "$checkout/compose.yml")"
    fi
    if [[ "$have" != "$want" ]]; then
      echo "installation $name runs Felix $have and $target needs Felix $want; upgrade does not move Felix, so nothing changed. The board cannot be moved to another Felix release yet: stay on your KBL release and do not reset it. See docs/quick-start.md." >&2
      exit 1
    fi
    compose_for
    curl -fsS http://127.0.0.1:8790/healthz >/dev/null 2>&1 \
      || { echo "installation $name is not running; dev/local.sh start --name $name first" >&2; exit 1; }
    # The new images first, so a failed pull or build leaves the running one alone.
    if [[ -n "$build" ]]; then
      commit="$(git -C "$checkout" rev-parse --short HEAD)"
      (cd "$checkout" && KBL_QUICKSTART=1 && source ./compose.sh && "${compose[@]}" build tracker dashboard)
      new_tracker="localhost/kbl-local-tracker:$commit"
      new_dashboard="localhost/kbl-local-dashboard:$commit"
      "$(engine_cmd)" tag kbl-tracker "$new_tracker"
      "$(engine_cmd)" tag kbl-dashboard "$new_dashboard"
    else
      new_tracker="ghcr.io/getfelix/kbl-tracker:${tag#v}"
      new_dashboard="ghcr.io/getfelix/kbl-dashboard:${tag#v}"
      for image in "$new_tracker" "$new_dashboard"; do
        "$(engine_cmd)" image inspect "$image" >/dev/null 2>&1 || "$(engine_cmd)" pull "$image"
      done
    fi
    read -r log_format writes <<<"$(formats)"
    drain_claims
    remember running "$log_format" "$writes"
    "${compose[@]}" stop tracker
    if ! file="$(backup "$log_format")"; then
      "${compose[@]}" start tracker
      echo "the backup failed, so nothing changed" >&2
      exit 1
    fi
    echo "backed up work.events to $file"
    switch_to "$new_tracker" "$new_dashboard"
    read -r log_format writes <<<"$(formats)"
    remember upgraded "$log_format" "$writes" "$file"
    echo "upgraded; the build before is kept in $dir/history.jsonl for dev/local.sh rollback"
    report
    ;;
  rollback)
    [[ -f "$dir/history.jsonl" ]] || { echo "installation $name has no upgrade to roll back" >&2; exit 1; }
    compose_for
    curl -fsS http://127.0.0.1:8790/healthz >/dev/null 2>&1 \
      || { echo "installation $name is not running; dev/local.sh start --name $name first, so its log format can be read" >&2; exit 1; }
    # The build before the last upgrade: the "running" line just above it.
    earlier="$(node -e 'const l=require("fs").readFileSync(process.argv[1],"utf8").trim().split("\n").map(JSON.parse);const u=l.map(e=>e.event).lastIndexOf("upgraded");const r=u>0?l.slice(0,u).reverse().find(e=>e.event==="running"):null;if(r)console.log(`${r.tracker} ${r.dashboard} ${r.writes_format}`)' "$dir/history.jsonl")"
    [[ -n "$earlier" ]] || { echo "installation $name has no upgrade to roll back" >&2; exit 1; }
    read -r old_tracker old_dashboard old_reads <<<"$earlier"
    read -r log_format writes <<<"$(formats)"
    if (( log_format > old_reads )); then
      echo "refused: the log is at format $log_format and $old_tracker reads up to format $old_reads, so it would stop at the first newer record." >&2
      echo "Going back now means restoring a backup from before the raise, which discards every record written since. Nothing was changed; see docs/upgrades.md." >&2
      exit 1
    fi
    drain_claims
    "${compose[@]}" stop tracker
    if ! file="$(backup "$log_format")"; then
      "${compose[@]}" start tracker
      echo "the backup failed, so nothing changed" >&2
      exit 1
    fi
    echo "backed up work.events to $file"
    switch_to "$old_tracker" "$old_dashboard"
    read -r log_format writes <<<"$(formats)"
    remember rolled_back "$log_format" "$writes" "$file"
    report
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
    sed -n '2,31p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
