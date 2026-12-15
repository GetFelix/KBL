import assert from 'node:assert/strict';
import test from 'node:test';
import type { ItemRow, Sources } from '../src/fold.ts';
import { CHAIN, diagnose, firstProblem, parseEligibility, type ChainRow, type Eligibility, type Inputs } from '../src/moving.ts';
import type { WorkerRow } from '../src/workers.ts';

const NOW = 10_000_000_000;
const MIN = 60_000;
const item = (o: Partial<ItemRow> & { id: string }): ItemRow => ({ title: o.id, stage: 'ready', tier: 1, format: 33, ...o });
const synced: Sources = { sources: [{ source: 'github', open: 3, arrived: 1, sync: { last_ms: NOW - MIN } }], stalled: [] };
const worker = (o: Partial<WorkerRow> = {}): WorkerRow => ({ worker: 'kbl-1', supervisor: 'sup', vendor: null, profile: null, model: null, started_ms: NOW - 60 * MIN, stopped_ms: null, finished: false, alive_ms: NOW - MIN, holds: null, ...o });
const asking = (eligible: number, first_unmet: string | null = null): Eligibility => ({
  ready: 1,
  paused: null,
  agents: [{ agent: 'kbl-1', asked_ms: NOW - MIN, stale: false, project: 'github:getfelix/kbl', steps: [{ constraint: 'ready', left: 1 }], eligible, first_unmet }],
});

// Everything moving: a source synced, work queued and ready, an agent may take it, a worker holds one with fresh progress.
const healthy: Inputs = {
  items: [item({ id: 'r1' }), item({ id: 'h1', stage: 'held', holder: 'kbl-1', active_ms: NOW - 2 * MIN, holder_alive_ms: NOW - MIN })],
  sources: synced,
  workers: [worker()],
  eligibility: asking(1),
  now: NOW,
};

const failing = (x: Inputs): ChainRow[] => diagnose(x).filter((r) => r.state === 'fail').map((r) => r.row);

test('a moving chain explains nothing and judges every row', () => {
  const rows = diagnose(healthy);
  assert.deepEqual(rows.map((r) => r.row), [...CHAIN]);
  assert.deepEqual(rows.map((r) => r.state), ['ok', 'ok', 'ok', 'ok', 'ok', 'ok']);
  assert.equal(firstProblem(rows), null);
});

// One fixture per row of the design's table: each produces that explanation and no other.
const cases: [ChainRow, Inputs, RegExp][] = [
  ['sync', { ...healthy, sources: { ...synced, stalled: [{ source: 'github', repo: 'GetFelix/KBL', status: 403 }] } }, /Sync failed: github cannot read GetFelix\/KBL \(HTTP 403\).*not known, not zero/],
  ['admission', { ...healthy, items: [item({ id: 't1', stage: 'triage' }), item({ id: 'p1', stage: 'proposed' })], workers: [] }, /^2 issues waiting for your review; 0 tasks ready\./],
  ['ready', { ...healthy, items: [item({ id: 'n1', stage: 'needs_you', needs: 'question' }), item({ id: 'b1', stage: 'blocked' }), item({ id: 'b2', stage: 'blocked', block: { at_ms: NOW, by: 'ana', reason: 'quota' } })] }, /Nothing is ready: 1 item waits on a person's decision, 1 on a dependency, 1 on a time or resource block/],
  ['match', { ...healthy, items: [item({ id: 'r1' })], eligibility: asking(0, 'kinds') }, /1 item ready, but no agent asking for work may take one\. kbl-1: none of the ready items is a kind it takes/],
  ['start', { ...healthy, items: [item({ id: 'r1' })], workers: [] }, /No worker is running/],
  ['progress', { ...healthy, items: [item({ id: 'h1', stage: 'held', holder: 'kbl-1', active_ms: NOW - 40 * MIN, holder_alive_ms: NOW - MIN })] }, /kbl-1 holds h1: process alive 1 min ago, last progress 40 min ago/],
];

for (const [row, inputs, says] of cases) {
  test(`the ${row} row explains its own case and no other`, () => {
    const rows = diagnose(inputs);
    assert.deepEqual(failing(inputs), [row]);
    const first = firstProblem(rows)!;
    assert.equal(first.row, row);
    assert.match(first.text, says);
    // The rows after the explanation depend on it, so they are not judged.
    const after = rows.slice(CHAIN.indexOf(row) + 1).filter((r) => r.state !== 'unknown');
    assert.ok(after.every((r) => r.state === 'skipped'), JSON.stringify(after));
  });
}

test('the start row tells a paused pool and an offline supervisor apart, and says what is not in the log', () => {
  const ready = [item({ id: 'r1' })];
  const paused = { ...healthy, items: ready, eligibility: { ...asking(0, 'claims_paused'), paused: 'upgrading' } };
  // Paused claims name themselves where the match row would, since they stop every claim.
  assert.match(diagnose({ ...paused, eligibility: { ...paused.eligibility, agents: [] } }).find((r) => r.row === 'start')!.text, /Claims are paused: upgrading/);
  const offline = diagnose({ ...healthy, items: ready, workers: [worker({ alive_ms: NOW - 20 * MIN })] }).find((r) => r.row === 'start')!;
  assert.equal(offline.state, 'fail');
  assert.match(offline.text, /supervisor is offline: it last vouched for a worker 20 min ago/);
  const capped = diagnose({ ...healthy, items: ready }).find((r) => r.row === 'start')!;
  assert.equal(capped.state, 'unknown');
  assert.match(capped.text, /not in the log, so check `kbl-mcp supervise status`/);
});

test('with no answer from the tracker, matching is named as unknown, not guessed', () => {
  const rows = diagnose({ ...healthy, eligibility: null });
  const match = rows.find((r) => r.row === 'match')!;
  assert.equal(match.state, 'unknown');
  assert.match(match.text, /did not say which agents may take the ready work/);
  assert.equal(firstProblem(rows), null);
});

test('a quiet hold is called stale only while its process is known to be alive', () => {
  const both = item({ id: 'h1', stage: 'held', holder: 'kbl-1', active_ms: NOW - 40 * MIN, holder_alive_ms: NOW - 20 * MIN });
  assert.deepEqual(failing({ ...healthy, items: [item({ id: 'r1' }), both] }), []);
});

test('counts open their items', () => {
  const rows = diagnose(healthy);
  const ready = rows.find((r) => r.row === 'ready')!.counts.find((c) => c.label === 'ready')!;
  assert.deepEqual([ready.n, new URLSearchParams(ready.search).get('stage')], [1, 'ready']);
});

test('the tracker’s answer is read, and anything else is no answer', () => {
  assert.equal(parseEligibility({ error: 'x' }), null);
  assert.deepEqual(parseEligibility({ ready: 2, paused: null, agents: [{ agent: 'a', eligible: 0, steps: [], first_unmet: 'tiers', asked_ms: 1, stale: false, project: null }, { nope: 1 }] })!.agents.map((a) => a.first_unmet), ['tiers']);
});

test('the sync row names each source’s last sync', () => {
  const two: Sources = { sources: [{ source: 'github', open: 1, arrived: 0, sync: { last_ms: NOW - 30_000 } }, { source: 'ado', open: 1, arrived: 0, sync: { last_ms: NOW - 45 * MIN } }], stalled: [] };
  assert.equal(diagnose({ ...healthy, sources: two })[0].text, 'Last sync: github just now, ado 45 min ago.');
});

test('the #596 case: 93 issues waiting for review and none ready reads that way, not as 93 issues', () => {
  const items = Array.from({ length: 93 }, (_, i) => item({ id: `k${i}`, stage: 'triage' }));
  const rows = diagnose({ items, sources: synced, workers: [worker()], eligibility: asking(0, 'none_ready'), now: NOW });
  const first = firstProblem(rows);
  assert.equal(first?.row, 'admission');
  assert.match(first!.text, /^93 issues waiting for your review; 0 tasks ready\./);
});
