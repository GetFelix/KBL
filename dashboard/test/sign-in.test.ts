import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Keeper, loginUrl, offer, parseSigned, renewIn, takeError, type AuthFetch } from '../src/sign-in.ts';

type Call = { url: string; method: string; headers?: Record<string, string>; credentials?: string };

const answering = (answers: Record<string, () => { status: number; body?: unknown }>) => {
  const calls: Call[] = [];
  const fetch: AuthFetch = async (url, init) => {
    calls.push({ url, ...init });
    const a = answers[url];
    if (!a) throw new Error('offline');
    const r = a();
    return { status: r.status, json: async () => r.body ?? null };
  };
  return { fetch, calls };
};

const signed = (person: string, expires = 900) => ({
  status: 200,
  body: { person, email: `${person}@example.com`, access_token: `at-${person}`, id_token: `id-${person}`, expires_in: expires, gateway: { url: 'ws://127.0.0.1:8788/ws', room: 'kbl' } },
});

const fakeTimers = () => {
  const pending = new Map<number, { fn: () => void; ms: number }>();
  let next = 0;
  return {
    pending,
    set: (fn: () => void, ms: number) => (pending.set(++next, { fn, ms }), next),
    clear: (h: unknown) => void pending.delete(h as number),
    fire() {
      const [[id, t]] = [...pending];
      pending.delete(id);
      t.fn();
    },
  };
};

test('the providers a tracker offers, and none from one without sign-in', async () => {
  const on = answering({ '/v1/auth/providers': () => ({ status: 200, body: { providers: [{ name: 'entra', label: 'Microsoft' }, { name: 3 }], allow_token_paste: true } }) });
  assert.deepEqual(await offer(on.fetch), { providers: [{ name: 'entra', label: 'Microsoft' }], allowTokenPaste: true });
  assert.equal(await offer(answering({ '/v1/auth/providers': () => ({ status: 404 }) }).fetch), null);
  assert.equal(await offer(answering({}).fetch), null);
});

test('a refresh answer is read, and a gateway the page may not use is dropped', () => {
  assert.equal(parseSigned({ person: 'gab' }), null);
  const s = parseSigned(signed('gab').body)!;
  assert.equal(s.accessToken, 'at-gab');
  assert.deepEqual(s.gateway, { url: 'ws://127.0.0.1:8788/ws', room: 'kbl' });
  const far = parseSigned({ ...signed('gab').body, gateway: { url: 'ws://gateway.example/ws', room: 'kbl' } })!;
  assert.equal(far.gateway, null);
  assert.equal(parseSigned({ ...signed('gab').body, id_token: null })!.idToken, null);
});

test('the keeper renews before expiry with the CSRF mark, and stops when the tracker ends the session', async () => {
  let answer = signed('gab', 900);
  const on = answering({ '/v1/auth/refresh': () => answer, '/v1/auth/logout': () => ({ status: 200 }) });
  const timers = fakeTimers();
  const seen: (string | null)[] = [];
  const keeper = new Keeper(on.fetch, timers, (s) => seen.push(s?.accessToken ?? null));
  assert.equal((await keeper.renew())?.person, 'gab');
  assert.deepEqual(on.calls[0], { url: '/v1/auth/refresh', method: 'POST', headers: { 'x-kbl-auth': '1' }, credentials: 'same-origin' });
  assert.equal([...timers.pending.values()][0].ms, 840_000);
  answer = { ...signed('gab', 900), body: { ...signed('gab').body, access_token: 'at-2' } };
  timers.fire();
  await new Promise((r) => setImmediate(r));
  assert.equal(keeper.current?.accessToken, 'at-2');
  answer = { status: 401 };
  timers.fire();
  await new Promise((r) => setImmediate(r));
  assert.equal(keeper.current, null);
  assert.equal(timers.pending.size, 0, 'nothing renews a session that ended');
  assert.deepEqual(seen, ['at-gab', 'at-2', null]);
});

test('a tracker that cannot be reached keeps the session and tries again soon', async () => {
  let up = true;
  const on = answering({ '/v1/auth/refresh': () => (up ? signed('gab') : { status: 502 }) });
  const timers = fakeTimers();
  const keeper = new Keeper(on.fetch, timers, () => {}, 5_000);
  await keeper.renew();
  up = false;
  assert.equal((await keeper.renew())?.person, 'gab');
  assert.equal([...timers.pending.values()][0].ms, 5_000);
});

test('callers at once share one refresh, since each one rotates the cookie', async () => {
  const on = answering({ '/v1/auth/refresh': () => signed('gab') });
  const keeper = new Keeper(on.fetch, fakeTimers(), () => {});
  await Promise.all([keeper.renew(), keeper.renew(), keeper.renew()]);
  assert.equal(on.calls.length, 1);
});

test('signing out ends the session at the tracker and here', async () => {
  const on = answering({ '/v1/auth/refresh': () => signed('gab'), '/v1/auth/logout': () => ({ status: 200 }) });
  const timers = fakeTimers();
  const keeper = new Keeper(on.fetch, timers, () => {});
  await keeper.renew();
  await keeper.signOut();
  assert.equal(keeper.current, null);
  assert.equal(timers.pending.size, 0);
  assert.deepEqual(on.calls.at(-1), { url: '/v1/auth/logout', method: 'POST', headers: { 'x-kbl-auth': '1' }, credentials: 'same-origin' });
});

test('short sessions still leave time to renew', () => {
  assert.equal(renewIn(900), 840_000);
  assert.equal(renewIn(60), 45_000);
  assert.equal(renewIn(5), 10_000);
});

test('the login link and the error coming back', () => {
  assert.equal(loginUrl('entra', '/?team=a&view=inbox'), '/v1/auth/login/entra?return=%2F%3Fteam%3Da%26view%3Dinbox');
  assert.deepEqual(takeError('?team=a&sign_in_error=unknown_person'), { message: 'Your email address is not on this tracker’s team list. Ask whoever runs the tracker to add it.', search: '?team=a' });
  assert.deepEqual(takeError('?sign_in_error=whatever'), { message: 'Sign-in failed.', search: '' });
  assert.deepEqual(takeError('?team=a'), { message: null, search: '?team=a' });
});
