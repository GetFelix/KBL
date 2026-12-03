#!/bin/sh
# Starts as root only to read the host-owned 0600 token file (root maps to the
# host user under rootless Podman, and bypasses the mode under Docker), copies it
# to a file the tracker's own user owns, then runs the tracker as that user.
set -eu
install -m 0600 "$KBL_TOKENS_SRC" /run/kbl/tokens.json
chown kbl:kbl /run/kbl/tokens.json
KBL_TRACKER_TOKENS_FILE=/run/kbl/tokens.json
export KBL_TRACKER_TOKENS_FILE
# Sign-in (docs/design/sign-in.md): a directory with sign-in.json and the secrets
# it names, copied the same way. A signing key the file asks to generate is made
# here by the tracker's own user.
if [ -n "${KBL_SIGN_IN_SRC:-}" ]; then
  # Mode first, owner last: without FOWNER, root cannot chmod what kbl owns.
  install -d -m 0700 /run/kbl/sign-in
  for f in "$KBL_SIGN_IN_SRC"/*; do
    install -m 0600 "$f" /run/kbl/sign-in/
  done
  chown -R kbl:kbl /run/kbl/sign-in
  KBL_SIGN_IN_FILE=/run/kbl/sign-in/sign-in.json
  export KBL_SIGN_IN_FILE
fi
exec setpriv --reuid=kbl --regid=kbl --clear-groups --no-new-privs kbl-tracker "$@"
