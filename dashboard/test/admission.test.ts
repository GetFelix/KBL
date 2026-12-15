import assert from 'node:assert/strict';
import test from 'node:test';
import { backfillLine, parseBackfill, parseWaiting, projectTarget, SKIP_TEXT, waitingLine } from '../src/admission.ts';

test('the preview is read, and says what queuing does', () => {
  const w = parseWaiting({ project: 'github:getfelix/kbl', waiting: 93, items: [{ item: 'k1', title: 'a' }, { bad: 1 }], more: false });
  assert.ok(w);
  assert.equal(w.items.length, 1);
  assert.match(waitingLine(w), /^93 issues wait for your review with no agent work queued\./);
  assert.match(waitingLine({ ...w, waiting: 0 }), /^No imported issue/);
  assert.match(waitingLine({ ...w, waiting: 300, more: true }), /The first 1 are queued now; run it again/);
  assert.equal(parseWaiting({ waiting: 1 }), null);
});

test('the result names created, skipped and failed, each skip with why', () => {
  const r = parseBackfill({ created: [{ item: 'k3', queued: ['k3-t', 'k3-a'] }], skipped: [{ item: 'k1', why: 'decided' }, { item: 'k2', why: 'closed' }], failed: [] });
  assert.ok(r);
  assert.deepEqual(r.created, ['k3']);
  assert.equal(backfillLine(r), 'Queued triage for 1 issue; skipped 2.');
  assert.equal(SKIP_TEXT[r.skipped[0]!.why], 'decided since the preview');
  assert.equal(backfillLine({ created: [], skipped: [{ item: 'k1', why: 'already_queued' }], failed: [{ item: 'k9', why: 'too_deep' }] }), 'Queued triage for 0 issues; skipped 1; 1 failed.');
  assert.equal(parseBackfill({ created: [] }), null);
});

test('a backfill names the shown project; none or unassigned names nothing', () => {
  assert.deepEqual(projectTarget('github:getfelix/kbl'), { source: 'github', repo: 'getfelix/kbl' });
  assert.equal(projectTarget('unassigned'), null);
  assert.equal(projectTarget(null), null);
});
