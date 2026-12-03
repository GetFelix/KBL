// The Content-Security-Policy the image writes at start (kbl-csp.sh): which gateways the page
// may reach, and that a bad origin stops the container.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('../kbl-csp.sh', import.meta.url));
const dir = mkdtempSync(join(tmpdir(), 'kbl-csp-'));
const signIn = join(dir, 'sign-in.json');
writeFileSync(signIn, JSON.stringify({ public_url: 'https://kbl.example.com', gateway: { url: 'wss://gw.example.com:8443/ws', room: 'kbl', client_id: 'kbl' }, providers: [] }, null, 2));

const run = (env, args = ['--print']) => spawnSync('sh', [script, ...args], { encoding: 'utf8', env: { PATH: process.env.PATH, KBL_SIGN_IN_FILE: join(dir, 'none.json'), ...env } });
const connect = (env) => {
  const r = run(env);
  assert.equal(r.status, 0, r.stderr);
  return r.stdout.match(/connect-src ([^;]*);/)[1];
};

test('the gateway in sign-in.json is allowed with no other setting', () => {
  assert.equal(connect({ KBL_SIGN_IN_FILE: signIn }), "'self' wss://gw.example.com:8443");
});

test('listed origins add to it', () => {
  assert.equal(connect({ KBL_SIGN_IN_FILE: signIn, KBL_GATEWAY_ORIGINS: 'wss://views.example.com  https://127.0.0.1:9' }), "'self' wss://gw.example.com:8443 wss://views.example.com https://127.0.0.1:9");
  assert.equal(connect({ KBL_GATEWAY_ORIGINS: 'wss://views.example.com' }), "'self' wss://views.example.com");
});

test('with neither, the gateways the page itself accepts', () => {
  assert.equal(connect({}), "'self' wss: ws://127.0.0.1:* ws://localhost:*");
});

test('a value that is not a ws, wss, http or https origin stops the container', () => {
  for (const bad of ["wss://a.example.com; script-src 'unsafe-inline'", 'wss://x/ws', 'ftp://x', '"wss://x"', '*', "wss://x'", 'ws://[::1]:9']) {
    const r = run({ KBL_GATEWAY_ORIGINS: bad });
    assert.notEqual(r.status, 0, bad);
    assert.match(r.stderr, /is not a ws, wss, http or https origin/, bad);
  }
});

test('the rest of the policy, written for nginx to include', () => {
  const out = join(dir, 'csp.conf');
  const r = run({ KBL_CSP_OUT: out, KBL_SIGN_IN_FILE: signIn }, []);
  assert.equal(r.status, 0, r.stderr);
  const line = readFileSync(out, 'utf8');
  assert.match(line, /^add_header Content-Security-Policy "[^"\n]+" always;\n$/);
  for (const part of ["default-src 'self'", "script-src 'self' 'wasm-unsafe-eval'", "frame-ancestors 'none'", "base-uri 'none'", "object-src 'none'", "style-src 'self';", "font-src 'self';"]) assert.ok(line.includes(part), part);
  assert.ok(!/fonts\.(googleapis|gstatic)/.test(line), 'fonts are served with the page');
});
