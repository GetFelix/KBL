// Syntax checks that need no dependencies: the dashboard frame's inline module, the
// scripts, and the rule that prose uses no em dashes.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const failures = [];
const syntax = (file, label) => {
  try { execFileSync(process.execPath, ['--check', file], { stdio: 'pipe' }); } catch (e) { failures.push(`${label}: ${e.stderr.toString().trim()}`); }
};

for (const page of ['intake-frame']) {
  const html = readFileSync(join(root, `prototype/${page}.html`), 'utf8');
  const inline = html.match(/<script type="module">([\s\S]*?)<\/script>/);
  if (!inline) failures.push(`prototype/${page}.html: no inline module script`);
  else {
    const file = join(mkdtempSync(join(tmpdir(), 'fa-lint-')), `${page}.mjs`);
    writeFileSync(file, inline[1]);
    syntax(file, `prototype/${page}.html`);
  }
}

for (const dir of ['scripts', 'scripts/lib', 'dev']) {
  for (const f of readdirSync(join(root, dir)).filter((f) => f.endsWith('.mjs'))) syntax(join(root, dir, f), `${dir}/${f}`);
}

for (const f of ['README.md', 'CONTRIBUTING.md', ...readdirSync(join(root, 'docs'), { recursive: true }).filter((f) => f.endsWith('.md')).map((f) => `docs/${f}`)]) {
  if (readFileSync(join(root, f), 'utf8').includes('—')) failures.push(`${f}: contains an em dash`);
}

// The chart's default image tag is its appVersion, so it must name a version the release publishes.
{
  const ws = readFileSync(join(root, 'Cargo.toml'), 'utf8').match(/\[workspace\.package\][^[]*?\nversion = "([^"]+)"/)?.[1];
  const chart = readFileSync(join(root, 'deploy/helm/kbl/Chart.yaml'), 'utf8');
  for (const key of ['version', 'appVersion']) {
    const v = chart.match(new RegExp(`^${key}: (\\S+)$`, 'm'))?.[1];
    if (v !== ws) failures.push(`deploy/helm/kbl/Chart.yaml: ${key} is ${v}, the workspace version is ${ws}`);
  }
}

// The image and the chart serve the dashboard under one Content-Security-Policy; only the
// gateway list differs.
{
  const policy = (file, gateways) => {
    const found = readFileSync(join(root, file), 'utf8').match(/add_header Content-Security-Policy "([^"]*(?:"[^"]*"[^"]*)*?)" always;/)?.[1];
    if (!found) failures.push(`${file}: no Content-Security-Policy`);
    return found?.replace(gateways, 'GATEWAYS');
  };
  const image = policy('dashboard/nginx.conf.template', '${KBL_GATEWAY_ORIGINS}');
  const chart = policy('deploy/helm/kbl/templates/dashboard.yaml', '{{ join " " .Values.dashboard.gatewayOrigins }}');
  if (image && chart && image !== chart) failures.push('the dashboard\'s Content-Security-Policy differs between dashboard/nginx.conf.template and the chart');
}

if (failures.length) { failures.forEach((f) => console.error('FAIL', f)); process.exit(1); }
console.log('lint ok');
