// node --test dev/lib/local-upgrade.test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const dev = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(dev, "local.sh");

// Fake engines first on PATH: a script that gets past its check reaches no containers.
function noEngine(extra) {
  const bin = mkdtempSync(join(tmpdir(), "no-engine-"));
  for (const name of ["docker", "podman"]) {
    writeFileSync(join(bin, name), "#!/bin/sh\nexit 3\n");
    chmodSync(join(bin, name), 0o755);
  }
  return { ...process.env, CONTAINER_ENGINE: "docker", PATH: `${bin}:${process.env.PATH}`, ...extra };
}

// The scripts beside a stack on Felix 0.8 in a checkout still numbered 0.7.0.
function checkoutCopy() {
  const root = mkdtempSync(join(tmpdir(), "checkout-"));
  mkdirSync(join(root, "dev", "lib"), { recursive: true });
  for (const file of ["local.sh", "up.sh", "compose.sh", "lib/felix-line.sh"]) {
    if (existsSync(join(dev, file))) copyFileSync(join(dev, file), join(root, "dev", file));
  }
  writeFileSync(join(root, "dev", "compose.yml"), "    image: ghcr.io/getfelix/felix-broker:0.8.1\n");
  writeFileSync(join(root, "Cargo.toml"), 'version = "0.7.0"\n');
  return root;
}

function installation(felix) {
  const home = mkdtempSync(join(tmpdir(), "local-upgrade-"));
  const stack = join(home, "old", "stack");
  mkdirSync(stack, { recursive: true });
  writeFileSync(join(home, "old", "install.json"), "{}\n");
  writeFileSync(join(stack, "compose.yml"), `    image: ghcr.io/getfelix/felix-broker:${felix}\n`);
  // Sourced only once the Felix check has passed.
  writeFileSync(join(stack, "compose.sh"), "exit 3\n");
  return home;
}

const upgrade = (home, ...args) =>
  spawnSync("bash", [script, "upgrade", "--name", "old", ...args], {
    env: noEngine({ KBL_LOCAL_HOME: home }),
    encoding: "utf8",
  });

test("upgrade refuses an installation on another Felix release line", () => {
  const run = upgrade(installation("0.7.2"), "--build");
  assert.equal(run.status, 1, run.stderr);
  assert.match(run.stderr, /runs Felix 0\.7 and this checkout needs Felix 0\.8/);
  // A restore cannot move the board, so reset would lose it.
  assert.match(run.stderr, /cannot be moved.*do not reset it/);
});

test("upgrade compares the installation with the release it moves to", () => {
  const down = upgrade(installation("0.8.1"), "--tag", "v0.7.0");
  assert.equal(down.status, 1, down.stderr);
  assert.match(down.stderr, /runs Felix 0\.8 and KBL v0\.7\.0 needs Felix 0\.7.*nothing changed/);
  // Within one line it goes on, past the check, to the installation's compose.sh.
  assert.equal(upgrade(installation("0.7.2"), "--tag", "v0.7.0").status, 3);
});

test("init refuses release images of another Felix and creates nothing", () => {
  const root = checkoutCopy();
  const home = mkdtempSync(join(tmpdir(), "local-init-"));
  for (const tag of [[], ["--tag", "v0.7.0"]]) {
    const run = spawnSync("bash", [join(root, "dev", "local.sh"), "init", "--name", "new", ...tag], {
      env: noEngine({ KBL_LOCAL_HOME: home }),
      encoding: "utf8",
    });
    assert.equal(run.status, 1, run.stderr);
    assert.match(run.stderr, /v0\.7\.0 images need Felix 0\.7.*stack is Felix 0\.8, so nothing was created/);
    assert.equal(existsSync(join(home, "new")), false);
  }
});

test("the quick start refuses published images of another Felix", () => {
  const root = checkoutCopy();
  const run = spawnSync("bash", [join(root, "dev", "up.sh")], {
    env: noEngine({ KBL_QUICKSTART: "1", KBL_IMAGE_TAG: "v0.7.0" }),
    encoding: "utf8",
  });
  assert.equal(run.status, 1, run.stderr);
  assert.match(run.stderr, /v?0\.7\.0 images need Felix 0\.7.*stack is Felix 0\.8/);
});
