`dev/up.sh` (and so the quick start) pulls the stack's published images before starting it and tries
again after 15, 30 and 60 seconds when a pull fails, so a registry answering 429 Too Many Requests for
a moment no longer stops the stack. Docker only; with Podman `up` pulls as before. CI's quick start
step now fails at the start itself when the start fails, rather than one step later at the first request.
