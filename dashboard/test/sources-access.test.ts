import assert from 'node:assert/strict';
import { test } from 'node:test';
import { accessMessage, pickTeam, refusalMessage, sourcesAccess } from '../src/sources-access.ts';

const OUT = { kind: 'signed-out' } as const;
const IN = { kind: 'signed-in', person: 'me', reviewLimit: 0 } as const;

test('signed out is the only state that offers a sign-in', () => {
  assert.deepEqual(sourcesAccess(OUT, false, null), { kind: 'signed-out' });
  assert.deepEqual(sourcesAccess(IN, false, 'default'), { kind: 'signed-out' });
  assert.match(accessMessage(sourcesAccess(OUT, false, null)), /Sign in/);
});

test('signed in with no team says who and what is missing, not "sign in"', () => {
  const a = sourcesAccess(IN, true, null);
  assert.deepEqual(a, { kind: 'no-team', person: 'me' });
  assert.equal(accessMessage(a), "You're signed in as me but not a member of any team. Ask an org admin to add you to one.");
  assert.doesNotMatch(accessMessage(a), /Sign in to/);
});

test('a person with a team can use the view', () => {
  assert.deepEqual(sourcesAccess(IN, true, 'default'), { kind: 'ready' });
  assert.equal(accessMessage({ kind: 'ready' }), '');
});

test('a refusal names the role or the setting that is wrong', () => {
  const refused = (why: string) => refusalMessage({ status: 'refused', reason: 'raw', why } as never);
  assert.match(refused('team_admin_required'), /needs team admin/);
  assert.match(refused('org_admin_required'), /org admin/);
  assert.match(refused('not_a_team_person'), /not a member of this team/);
  assert.match(refused('teams_off'), /KBL_ORG_NAMESPACE/);
  assert.equal(refused('other'), 'raw');
});

test('the team is the named one, else the first of the person, else none', () => {
  assert.equal(pickTeam('beta', ['alpha', 'beta']), 'beta');
  assert.equal(pickTeam(null, ['alpha', 'beta']), 'alpha');
  assert.equal(pickTeam(undefined, []), null);
});

test('a sign-in in progress shows no button, and a refusal shows its reason', () => {
  const checking = sourcesAccess({ kind: 'checking' }, false, null);
  assert.deepEqual(checking, { kind: 'checking' });
  assert.equal(accessMessage(checking), 'Checking sign-in...');
  const refused = sourcesAccess({ kind: 'refused', reason: 'You are in 2 teams; open the page with ?team=.' }, false, null);
  assert.equal(accessMessage(refused), 'You are in 2 teams; open the page with ?team=.');
});

test('a worker that keeps rules in a file is named in the refusal', () => {
  const o = { status: 'refused', why: 'config_conflict', reason: 'raw' } as never;
  assert.match(refusalMessage(o), /ingest\.json/);
});
