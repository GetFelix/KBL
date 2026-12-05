import assert from 'node:assert/strict';
import test from 'node:test';
import type { ItemRow } from '../src/fold.ts';
import { CAN, checkBlock, clipBytes, MAX_BLOCK_REASON, needsLine, request, sendThen, unflagReturnsWait, type Outcome } from '../src/writes.ts';

const item = (o: Partial<ItemRow> = {}): ItemRow => ({ id: 'w', title: 'w', stage: 'needs_you', tier: 1, needs: 'flagged', flagged: true, format: 16, ...o });
const waiting = (why: 'waits_on_outside' | 'waits_on_person', o: Partial<ItemRow> = {}) => item({ wait: { why, reason: 'needs a Felix 0.8 release' }, ...o });

test('an item released to wait on something outside offers a block, and its unflag asks first', () => {
  const outside = waiting('waits_on_outside');
  assert.equal(CAN.block(outside), true);
  assert.equal(CAN.block(waiting('waits_on_person')), false);
  assert.equal(CAN.block(waiting('waits_on_outside', { format: 15 })), false);
  assert.equal(CAN.block(item()), false);
  assert.equal(unflagReturnsWait(outside, 1000), true);
  assert.equal(unflagReturnsWait(waiting('waits_on_person'), 1000), true);
  assert.equal(unflagReturnsWait(item(), 1000), false);
  // A block that still holds keeps agents off it, so unflagging hands it to nobody.
  const block = { at_ms: 0, by: 'ana', reason: 'no release', until_ms: 2000 };
  assert.equal(unflagReturnsWait(waiting('waits_on_outside', { block }), 1000), false);
  assert.equal(unflagReturnsWait(waiting('waits_on_outside', { block }), 3000), true);
  assert.equal(needsLine(outside), 'An agent released it: it waits on something outside');
  assert.equal(needsLine(waiting('waits_on_person')), 'An agent released it: it waits on a person');
  assert.equal(needsLine(item()), 'A person moved it here');
});

test('a block is sent before the unflag, and the form names what is missing', () => {
  assert.deepEqual(request('w', { kind: 'block', reason: 'no release', resource: 'felix-0.8', until_ms: null }), {
    path: '/v1/work/block',
    body: { item: 'w', reason: 'no release', resource: 'felix-0.8' },
    then: { path: '/v1/work/unflag', body: { item: 'w' } },
  });
  const now = new Date('2026-12-04T12:00:00').getTime();
  const check = (o: Partial<{ reason: string; resource: string; until: string }>) => checkBlock({ reason: 'r', resource: '', until: '', ...o }, now);
  assert.deepEqual(check({ resource: ' felix-0.8 ' }), { kind: 'block', reason: 'r', resource: 'felix-0.8', until_ms: null });
  assert.deepEqual(check({ until: '2026-12-10' }), { kind: 'block', reason: 'r', resource: null, until_ms: new Date('2026-12-10T00:00:00').getTime() });
  const field = (o: Parameters<typeof check>[0]) => (check(o) as { field: string }).field;
  assert.equal(field({}), 'resource');
  assert.equal(field({ resource: 'two words' }), 'resource');
  assert.equal(field({ until: '2026-12-04' }), 'until');
  assert.equal(field({ until: '2028-01-01' }), 'until');
  assert.equal(field({ resource: 'a', reason: '  ' }), 'reason');
  assert.equal(field({ resource: 'a', reason: 'é'.repeat(151) }), 'reason');
  assert.equal(clipBytes('é'.repeat(200), MAX_BLOCK_REASON), 'é'.repeat(150));
});

test('the unflag follows a block that landed or was already set, and never one that was refused', async () => {
  const req = request('w', { kind: 'block', reason: 'r', resource: 'x', until_ms: null });
  const run = async (...answers: Outcome[]) => {
    const sent: string[] = [];
    const o = await sendThen(async (r) => {
      sent.push(r.path);
      return answers[sent.length - 1]!;
    }, req);
    return { sent, o };
  };
  const ok: Outcome = { status: 'ok', offset: 1 };
  assert.deepEqual((await run(ok, ok)).sent, ['/v1/work/block', '/v1/work/unflag']);
  assert.deepEqual((await run({ status: 'refused', why: 'no_change', reason: 'same' }, ok)).sent, ['/v1/work/block', '/v1/work/unflag']);
  assert.deepEqual((await run({ status: 'refused', why: 'bad_block', reason: 'no' })).sent, ['/v1/work/block']);
  assert.deepEqual((await run({ status: 'failed', reason: 'down' })).sent, ['/v1/work/block']);
  const half = await run(ok, { status: 'failed', reason: 'down' });
  assert.deepEqual(half.o, { status: 'failed', reason: 'It is blocked, so no agent can claim it, but it is still in Needs you: down' });
});
