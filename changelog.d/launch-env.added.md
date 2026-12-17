Supervised workers in a container (`format_39`). A launch profile's
`environment = { kind = "container", image, network, runtime, mounts }` has the
supervisor start the worker with `docker run` or `podman run`, built as an argv
with no shell: an image pinned by its `sha256` digest, `--network none` or a
network the operator made (never `host`), all capabilities dropped, the
supervisor's uid, the workdir as the only writable host path, and the worker's
variables in a private env file rather than on the command line. No runtime
socket and nothing of the host's home is mounted unless listed, read-only by
default. A stop removes the container by name. `worker_started` records
`environment: {kind, image, network}`, which `GET /v1/work/workers` and the
worker rows show; a host worker records none and needs no new format.
See `docs/design/supervise.md#environments-format-39-built`. The new golden
`wasm/golden/format_39` replays container workers started before and after
the raise, an image with a tag alone refused, and a host worker beside them.
