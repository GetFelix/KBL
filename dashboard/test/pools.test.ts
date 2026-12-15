import { strict as assert } from 'node:assert';
import { test } from 'node:test';
import { newRequestId, parsePools, poolProject, poolStatus, poolsFor, requestCount, type PoolRow } from '../src/pools.ts';

const NOW = 1_800_000_000_000;

function row(over: Partial<PoolRow> = {}): PoolRow {
  return { supervisor: 'kblsup', project: 'github:getfelix/kbl', repo: 'GetFelix/KBL', online: true, seen_ms: NOW - 2_000, live: 0, target: 0, paused: null, busy: 0, request: null, ...over };
}

test('the tracker answer is read, with the project key lowercased like the page', () => {
  const rows = parsePools({
    supervisors: [
      { supervisor: 'kblsup', project: { source: 'github', repo: 'GetFelix/KBL' }, online: true, seen_ms: 5, live: 1, target: 2, paused: null, busy: 1, request: { request: 'r-1', count: 2, by: 'gab', at_ms: 3, ack: { applied: true, live: 1, at_ms: 4 } } },
      { supervisor: 'loose', project: null, online: false, seen_ms: null, live: 0, target: null, busy: 0, request: null },
      { nonsense: true },
    ],
  });
  assert.ok(rows);
  assert.equal(rows.length, 2);
  assert.equal(rows[0]!.project, 'github:getfelix/kbl');
  assert.equal(rows[0]!.repo, 'GetFelix/KBL');
  assert.deepEqual(rows[0]!.request?.ack, { applied: true, reason: null, live: 1, at_ms: 4 });
  assert.equal(rows[1]!.project, null);
  assert.equal(parsePools({}), null);
});

test('a project shows only its own supervisors', () => {
  const rows = [row(), row({ supervisor: 'felixsup', project: 'github:getfelix/felix' })];
  assert.deepEqual(poolsFor(rows, 'github:getfelix/kbl').map((r) => r.supervisor), ['kblsup']);
  assert.equal(poolsFor(rows, null).length, 2);
  assert.equal(poolsFor(rows, 'unassigned').length, 0);
});

test('Requested, then Acknowledged, then the counts', () => {
  const req = { request: 'r-1', count: 2, by: 'gab', at_ms: NOW - 1_000, ack: null };
  assert.equal(poolStatus(row({ request: req }), NOW).label, 'Requested');
  const acked = { ...req, ack: { applied: true, reason: null, live: 0, at_ms: NOW - 1_000 } };
  assert.equal(poolStatus(row({ request: acked, target: 2 }), NOW).label, 'Acknowledged');
  // A target of two with no eligible work is waiting, not two running workers.
  assert.equal(poolStatus(row({ request: acked, target: 2 }), NOW + 60_000).label, 'Waiting for work (0/2 live)');
  assert.equal(poolStatus(row({ request: acked, target: 2, live: 2, busy: 1 }), NOW + 60_000).label, 'Running (2/2 live, 1 busy)');
  assert.equal(poolStatus(row({ request: acked, target: 2, live: 1, busy: 1 }), NOW + 60_000).label, 'Running (1/2 live, 1 busy)');
});

test('an offline supervisor says so, with the request that waits for it', () => {
  const s = poolStatus(row({ online: false, request: { request: 'r-1', count: 2, by: 'gab', at_ms: NOW, ack: null } }), NOW);
  assert.equal(s.label, 'Supervisor offline');
  assert.match(s.detail, /request for 2 workers waits/);
  assert.match(poolStatus(row({ online: false, seen_ms: null }), NOW).detail, /has not checked in since the tracker started/);
});

test('a refusal and a pause say why; a pool asked for 0 is stopped', () => {
  const refused = { request: 'r-1', count: 65, by: 'gab', at_ms: NOW, ack: { applied: false, reason: 'count must be 1 to 64', live: 0, at_ms: NOW } };
  const s = poolStatus(row({ request: refused }), NOW);
  assert.equal(s.label, 'Refused');
  assert.match(s.detail, /count must be 1 to 64/);
  assert.equal(poolStatus(row({ paused: 'workers keep failing', target: 2 }), NOW).label, 'Paused');
  const stopped = { request: 'r-2', count: 0, by: 'gab', at_ms: NOW - 60_000, ack: { applied: true, reason: null, live: 0, at_ms: NOW - 60_000 } };
  assert.equal(poolStatus(row({ request: stopped }), NOW).label, 'Stopped');
});

test('a request id is a key the tracker takes, and new each time', () => {
  const a = newRequestId(NOW, () => 0.5);
  const b = newRequestId(NOW, () => 0.25);
  assert.match(a, /^[A-Za-z0-9_-]{1,64}$/);
  assert.notEqual(a, b);
});

test('the count is 0 to 64 whole workers', () => {
  assert.equal(requestCount('2'), 2);
  assert.equal(requestCount(' 0 '), 0);
  assert.equal(requestCount('64'), 64);
  for (const bad of ['', '65', '-1', '1.5', 'two', '100']) assert.equal(requestCount(bad), null, bad);
});

test('a request names the shown project, which the tracker holds to the supervisor binding', () => {
  assert.deepEqual(poolProject('github:getfelix/kbl'), { source: 'github', repo: 'getfelix/kbl' });
  assert.equal(poolProject('unassigned'), null);
  assert.equal(poolProject(null), null);
  assert.equal(poolProject('github:'), null);
});
