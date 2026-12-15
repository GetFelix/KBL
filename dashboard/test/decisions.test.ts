import assert from 'node:assert/strict';
import test from 'node:test';
import type { ItemRow } from '../src/fold.ts';
import { ageText, alreadyAnswered, answeredRows, answeredStatus, decisionFacts, factsLine, noteRecord, OVERDUE_MS, waitingElsewhere, type Answered } from '../src/decisions.ts';
import { inboxKind, kindCounts } from '../src/inbox.ts';

const item = (o: Partial<ItemRow> & { id: string }): ItemRow => ({ title: o.id, stage: 'ready', tier: 1, format: 14, ...o });
const DAY = 24 * 60 * 60 * 1000;

test('a waiting item names its owner, its age, what it holds back and the agent’s recommendation', () => {
  const q = item({ id: 'q', stage: 'needs_you', needs: 'question', question: 4, options: ['rust', 'go'], default: 'rust', waiting_ms: 1_000, holds_up: 2, assignee: { person: 'gabriel' } });
  const f = decisionFacts(q, 1_000 + 5 * 60 * 60 * 1000);
  assert.deepEqual(f, { owner: 'gabriel', ageMs: 5 * 60 * 60 * 1000, overdue: false, blocks: 2, recommended: 'rust' });
  assert.equal(factsLine(f), 'Owner: gabriel · waiting 5 h · blocks 2 items');
});

test('a wait with no owner is overdue after a day, and only marked so', () => {
  const q = item({ id: 'q', stage: 'needs_you', needs: 'question', question: 4, options: ['a', 'b'], default: 'a', waiting_ms: 0 });
  assert.equal(decisionFacts(q, OVERDUE_MS).overdue, false);
  const late = decisionFacts(q, OVERDUE_MS + 1);
  assert.equal(late.overdue, true);
  assert.equal(factsLine(late), 'No owner: anyone in the team may answer · waiting 24 h · overdue');
  // An owned wait is never overdue: its owner has it.
  assert.equal(decisionFacts({ ...q, assignee: { person: 'ana' } }, 3 * DAY).overdue, false);
  // A row from an older build has no time, so nothing is claimed about its age.
  assert.deepEqual([decisionFacts({ ...q, waiting_ms: undefined }, 3 * DAY).ageMs, decisionFacts({ ...q, waiting_ms: undefined }, 3 * DAY).overdue], [null, false]);
});

test('ages read in minutes, hours, then days', () => {
  assert.deepEqual([ageText(30_000), ageText(5 * 60_000), ageText(47 * 3_600_000), ageText(3 * DAY)], ['under a minute', '5 min', '47 h', '3 d']);
});

test('an item waiting on something outside is apart from the questions', () => {
  const outside = item({ id: 'o', stage: 'needs_you', needs: 'flagged', flagged: true, wait: { why: 'waits_on_outside', reason: 'registry down' } });
  const onPerson = item({ id: 'p', stage: 'needs_you', needs: 'flagged', flagged: true, wait: { why: 'waits_on_person', reason: 'needs a key' } });
  assert.deepEqual([inboxKind(outside), inboxKind(onPerson)], ['outside', 'decision']);
  assert.deepEqual(kindCounts([outside, onPerson]), { question: 0, triage: 0, review: 0, decision: 1, outside: 1 });
});

const answer = (item: string, question: number, text: string, chosen?: string) => ({ kind: 'answer', item, question, by: 'gabriel', actor: 'person', text: { text }, ...(chosen ? { chosen } : {}) });

test('an answer waits for a worker, then names the one that picked it up, then leaves', () => {
  let a: ReadonlyMap<string, Answered> = new Map();
  a = noteRecord(a, 7, answer('r1', 4, 'the rust one'));
  const waiting = item({ id: 'r1', title: 'Pick a language' });
  assert.deepEqual(answeredRows([waiting], a), [{ item: 'r1', title: 'Pick a language', by: 'gabriel', answer: 'the rust one', holder: null }]);
  assert.equal(answeredStatus(answeredRows([waiting], a)[0]), 'Answered, waiting for a worker');
  // The first claim after the answer is the worker that takes it up; a later one does not replace it.
  a = noteRecord(a, 9, { kind: 'claimed', item: 'r1', by: 'agent3', attempt: 2 });
  const again = noteRecord(a, 10, { kind: 'claimed', item: 'r1', by: 'agent4', attempt: 3 });
  assert.equal(again.get('r1')!.pickedUp!.agent, 'agent3');
  const held = { ...waiting, stage: 'in_progress', holder: 'agent3', held_attempt: 2 };
  assert.equal(answeredStatus(answeredRows([held], a)[0]), 'Picked up by agent3, attempt 2');
  // It leaves once the item finishes, its worker lets it go, or it asks again.
  assert.deepEqual(answeredRows([{ ...held, stage: 'in_review' }], a), []);
  assert.deepEqual(answeredRows([{ ...held, holder: null, stage: 'ready' }], a), []);
  assert.deepEqual(answeredRows([{ ...held, stage: 'needs_you', question: 12 }], a), []);
  assert.equal(noteRecord(a, 12, { kind: 'question', item: 'r1', attempt: 2, text: { text: 'which version?' } }).has('r1'), false);
});

test('records that are not about an answered item leave the map as it was', () => {
  const a = noteRecord(new Map(), 7, answer('r1', 4, 'yes'));
  for (const r of [null, 'x', { kind: 'claimed', item: 'r2', by: 'agent1' }, { kind: 'progress', item: 'r1' }]) assert.equal(noteRecord(a, 8, r), a);
});

test('a second answer to the same question shows the one recorded', () => {
  const a = noteRecord(new Map(), 7, answer('r1', 4, 'faster to ship', 'go'));
  assert.equal(alreadyAnswered(a, 'r1', 4), 'Already answered by gabriel: go: faster to ship');
  // A later question on the same item is a new one to answer.
  assert.equal(alreadyAnswered(a, 'r1', 12), null);
  assert.equal(alreadyAnswered(a, 'r2', 4), null);
});

test('under a project, what waits on you elsewhere is counted, so the global inbox is a click away', () => {
  const here = item({ id: 'a', stage: 'needs_you', needs: 'question', question: 1, project: 'github:o/a' });
  const there = item({ id: 'b', stage: 'needs_you', needs: 'question', question: 2, project: 'github:o/b' });
  const theirs = item({ id: 'c', stage: 'needs_you', needs: 'question', question: 3, project: 'github:o/b', assignee: { person: 'ana' } });
  assert.equal(waitingElsewhere([here], [here, there, theirs], 'gabriel', 'github:o/a'), 1);
  assert.equal(waitingElsewhere([here, there, theirs], [here, there, theirs], 'gabriel', null), 0);
});
