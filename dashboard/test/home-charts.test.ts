// The Home charts' pure parts: axis ticks, dot stacking, the cumulative flow's window, the System wording.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { countTicks, durationTicks, flowWindow, FLOW, swarm, systemHealth, tickLabel, WAITS, FLOW_BANDS, type CumulativeFlow } from '../src/home.ts';

const S = 1000;
const M = 60 * S;
const H = 60 * M;
const D = 24 * H;

test('duration ticks are round values in one whole unit, never 36s', () => {
  assert.deepEqual(durationTicks(36 * S).map(tickLabel), ['0', '10s', '20s', '30s', '40s']);
  assert.deepEqual(durationTicks(61 * S).map(tickLabel), ['0', '30s', '1m', '90s']);
  assert.deepEqual(durationTicks(7 * M).map(tickLabel), ['0', '2m', '4m', '6m', '8m']);
  for (const max of [1, 36 * S, 61 * S, 7 * M, 3 * H + 1, 40 * H, 9 * D, 20 * D]) {
    const t = durationTicks(max);
    assert.equal(t[0], 0);
    assert.ok(t.length <= 6, `${max}: ${t.length} ticks`);
    assert.ok(t[t.length - 1]! >= max, `${max}: the axis covers the data`);
    for (const v of t) assert.match(tickLabel(v), /^(0|\d+[smhd])$/, `${max}: ${v} reads as a whole unit`);
  }
});

test('any range from seconds to years gets three to six ascending round ticks', () => {
  const Y = 365 * D;
  for (const max of [45 * S, 50 * M, 20 * H, 9 * D, 1116 * D, 5 * Y]) {
    const t = durationTicks(max);
    assert.ok(t.length >= 3 && t.length <= 6, `${max}: ${t.length} ticks (${t.map(tickLabel)})`);
    assert.ok(t.every((v, i) => i === 0 || v > t[i - 1]!), `${max}: ascending`);
    assert.match(t.map(tickLabel).join(' '), /^0( \d+[smhdy])+$/);
  }
  assert.deepEqual(durationTicks(1116 * D).map(tickLabel), ['0', '1y', '2y', '3y', '4y']);
  assert.deepEqual(durationTicks(60 * D).map(tickLabel), ['0', '30d', '60d']);
});

test('tick labels pick the largest whole unit', () => {
  assert.deepEqual([0, 30 * S, 5 * M, 2 * H, 36 * H, 7 * D].map(tickLabel), ['0', '30s', '5m', '2h', '36h', '7d']);
});

test('count ticks are round and cover the data', () => {
  assert.deepEqual(countTicks(0), [0, 1]);
  assert.deepEqual(countTicks(42), [0, 20, 40, 60]);
  assert.deepEqual(countTicks(7), [0, 2, 4, 6, 8]);
});

test('dots at the same height spread sideways, and none overlap', () => {
  const ys = Array.from({ length: 21 }, () => 100);
  const xs = swarm(ys, 9, 5);
  assert.equal(new Set(xs.slice(0, 11)).size, 11, 'the first eleven take the eleven slots');
  assert.deepEqual(swarm([100, 20], 9, 5), [0, 0], 'far apart in height, same column');
  assert.deepEqual(swarm([100, 104], 9, 5), [0, 1], 'close in height, the second steps aside');
  assert.deepEqual(swarm([100, 100], 9, 0), [0, 0], 'no room sideways, no offset');
});

const day = (end_ms: number, counts: Record<string, number>): CumulativeFlow['days'][number] => ({ end_ms, counts, total: Object.values(counts).reduce((a, b) => a + b, 0) });
const flow = (...days: CumulativeFlow['days']): CumulativeFlow => ({ partial: false, days });

test('the cumulative flow starts at its first day with data and plots from three days', () => {
  const empty = Array.from({ length: 13 }, (_, i) => day(i, {}));
  const one = flowWindow(flow(...empty, day(13, { ready: 4 })));
  assert.equal(one.flow!.days.length, 1, 'thirteen empty days are not part of the window');
  assert.equal(one.plot, false, 'one day is a note, not a plot');
  assert.equal(flowWindow(flow(...empty, day(12, { ready: 1 }), day(13, { ready: 4 }))).plot, false);
  const three = flowWindow(flow(...empty.slice(2), day(11, { ready: 1 }), day(12, { ready: 2 }), day(13, { ready: 4 })));
  assert.equal(three.flow!.days.length, 3);
  assert.equal(three.plot, true);
  const gap = flowWindow(flow(day(0, { ready: 1 }), day(1, {}), day(2, { ready: 1 })));
  assert.equal(gap.flow!.days.length, 3, 'an empty day after data stays in the window');
  assert.deepEqual(flowWindow(flow(day(0, {}), day(1, {}))), { flow: { partial: false, days: [] }, plot: false });
  assert.deepEqual(flowWindow(null), { flow: null, plot: false });
});

test('the legend order is the Flow row order and covers every band', () => {
  const order = [...FLOW, ...WAITS];
  assert.deepEqual(order, ['triage', 'proposed', 'ready', 'held', 'in_review', 'needs_you', 'blocked']);
  assert.deepEqual([...order].sort(), [...FLOW_BANDS].sort());
});

test('a system with no sync reported says so plainly and carries no check', () => {
  const now = 10 * H;
  const mute = (n: number) => ({ sources: Array.from({ length: n }, (_, i) => ({ source: `github:${i}`, open: 1, arrived: 0 })), stalled: [] });
  const one = systemHealth(mute(1), [], now);
  assert.equal(one.quiet, '1 source, no sync reported yet');
  assert.equal(one.allReported, false);
  assert.equal(systemHealth(mute(3), [], now).quiet, '3 sources, no sync reported yet');
  const sync = { last_ms: now - M, lag_ms: 0, poll_ms: 5 * M };
  const half = systemHealth({ sources: [{ source: 'a', open: 1, arrived: 0, sync }, { source: 'b', open: 1, arrived: 0 }], stalled: [] }, [], now);
  assert.equal(half.quiet, '1 of 2 sources report sync times.');
  assert.equal(half.allReported, false);
  const all = systemHealth({ sources: [{ source: 'a', open: 1, arrived: 0, sync }], stalled: [] }, [], now);
  assert.equal(all.quiet, 'All sources synced');
  assert.equal(all.allReported, true);
});
