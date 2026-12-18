# Developing

You need Node 22 or later, Python 3, a Chrome or Chromium, and Rust 1.97 or later for the crates. From the repository root:

```bash
# Syntax of the page and scripts, and no em dashes in the docs
node scripts/lint.mjs

# Rewrite the fixtures; `git diff prototype` should stay empty
python3 prototype/make-intake-fixture.py

# Fold the dashboard fixtures: My queue, the board, the review limit, metrics, actions, the burst,
# and the decision replay (story, explanation at a step, fork, redo limit)
node scripts/check-intake.mjs

# Build and test the Rust crates
cargo test --workspace

# Run the previous build of the tracker and this one over the same log (needs the dev stack in docs/dev-stack.md, and a
# checkout of the previous commit built into its own target directory)
KBL_TRACKER_OLD=<previous>/kbl-tracker KBL_MCP_OLD=<previous>/kbl-mcp node dev/check-upgrade.mjs

# Test the dashboard, the Dioxus app in app/ (docs/design/dioxus-port.md says how to run it; Linux needs the
# WebKitGTK headers the desktop build links)
cd app && cargo test --locked --no-default-features --features desktop && cd ..

# Serve the repository, then open http://localhost:8000/prototype/intake-frame.html (?view=queue|list|board|metrics, ?fixture=fixture-work-capped.json, fixture-work-burst.json or fixture-work-quiet.json, ?select=gh-801, ?theme=light, ?density=compact;
# fixture-work-replay.json with ?story=gh-792 opens the decision replay, ?story=gh-795 the redo limit)
python3 -m http.server 8000
```

`check-intake.mjs` looks for Chrome, Chromium or Edge in the usual install paths; set `CHROME` to a binary
otherwise. Chrome gets 60 s to start (`CHROME_STARTUP_MS` changes that); if it exits or never comes up, the error
includes its exit code and stderr. The launcher is `scripts/lib/browser.mjs`; new checks should use it.
`scripts/shoot-intake.mjs` takes the stills in `docs/screenshots/` from the same page, including every view and state in both themes under `docs/screenshots/ux/`.
Press `?` in the frame for its keys, or `Ctrl+K` for the command palette. [docs/usability-test.md](usability-test.md) is the script for testing it with people.
`prototype/intake-frame.html?demo=1` (add `&theme=light` for the light theme) plays a 30-second scripted story from `prototype/fixture-work-demo.json`: records only, nothing generated. `scripts/record-demo.mjs` records it frame by frame to mp4 and webp; the page owns its clock, so no frame is dropped.

CI runs five jobs: lint (with the fixture regeneration), dashboard frame, the Rust checks (format, clippy, tests), the dashboard build (WebAssembly fold, TypeScript checks, tests, Vite build) and the dev stack (which also creates a run, checks that creating it again is refused, and starts `kbl-mcp` to list its tools), and requires the `CI ok` check.
