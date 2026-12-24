# Which Felix release line a stack runs. A KBL client refuses a broker of
# another line, so images and broker have to agree. Sourced by local.sh and up.sh.

# The major.minor of the broker image a compose file pins.
felix_line() {
  sed -n 's|.*ghcr.io/getfelix/felix-broker:\([0-9]*\.[0-9]*\).*|\1|p' "$1"
}

# The line the published images of a KBL tag need. Releases up to 0.7 are known;
# a later one is taken to need what the compose file of this checkout ($2) pins.
tag_felix_line() {
  case "${1#v}" in
    0.1.*) echo 0.6 ;;
    0.[2-7].*) echo 0.7 ;;
    *) felix_line "$2" ;;
  esac
}
