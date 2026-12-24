// node --test dev/lib/local-upgrade.test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = join(dirname(fileURLToPath(import.meta.url)), "..", "local.sh");

test("upgrade refuses an installation on another Felix release line", () => {
  const home = mkdtempSync(join(tmpdir(), "local-upgrade-"));
  const stack = join(home, "old", "stack");
  mkdirSync(stack, { recursive: true });
  writeFileSync(join(home, "old", "install.json"), "{}\n");
  writeFileSync(join(stack, "compose.yml"), "    image: ghcr.io/getfelix/felix-broker:0.7.2\n");
  // Sourced only once the Felix check has passed.
  writeFileSync(join(stack, "compose.sh"), "exit 3\n");
  const run = spawnSync("bash", [script, "upgrade", "--name", "old", "--build"], {
    env: { ...process.env, KBL_LOCAL_HOME: home },
    encoding: "utf8",
  });
  assert.equal(run.status, 1, run.stderr);
  assert.match(run.stderr, /runs Felix 0\.7 and this checkout needs Felix 0\.8/);
  // A restore cannot move the board, so reset would lose it.
  assert.match(run.stderr, /cannot be moved.*do not reset it/);
});
