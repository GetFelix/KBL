import assert from 'node:assert/strict';
import { test } from 'node:test';
import { accessMessage, pickTeam, refusalMessage, sourcesAccess } from '../src/sources-access.ts';

test('signed out is the only state that offers a sign-in', () => {
  assert.deepEqual(sourcesAccess(null, null), { kind: 'signed-out' });
  assert.deepEqual(sourcesAccess(null, 'default'), { kind: 'signed-out' });
  assert.match(accessMessage(sourcesAccess(null, null)), /Sign in/);
});

test('signed in with no team says who and what is missing, not "sign in"', () => {
  const a = sourcesAccess('me', null);
  assert.deepEqual(a, { kind: 'no-team', person: 'me' });
  assert.equal(accessMessage(a), "You're signed in as me but not a member of any team. Ask an org admin to add you to one.");
  assert.doesNotMatch(accessMessage(a), /Sign in to/);
});

test('a person with a team can use the view', () => {
  assert.deepEqual(sourcesAccess('me', 'default'), { kind: 'ready' });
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
