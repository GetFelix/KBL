import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  budgetRequest,
  createdId,
  createNotice,
  describedBy,
  newRequestKey,
  refusedField,
  rightAfter,
  rightBackoff,
  rightNeedsRead,
  RIGHT_TTL_MS,
  formControls,
  isInvalid,
  knownPeople,
  linkSpecRequest,
  newFeatureRequest,
  ownerRequest,
  parseCreateRight,
  parseSources,
  publishControl,
  repoProblem,
  sourceChoices,
  type NewFeatureForm,
} from '../src/feature-forms.ts';
import type { ControlContext, FeaturePage, Viewer } from '../src/features.ts';

const form = (over: Partial<NewFeatureForm> = {}): NewFeatureForm => ({ title: 'Retention windows', source: 'github', repo: 'GetFelix/felix', owner: 'ana', upstream: '', items: '', depth: '', ...over });
const viewer = (over: Partial<Viewer> = {}): Viewer => ({ person: 'lee', role: 'viewer', owner: false, decide: false, comment: false, propose: false, close: false, retry: false, ...over });
const ctx = (v: Viewer | null, signedIn = true): ControlContext => ({ signedIn, checking: false, viewer: v });
const page = (over: Partial<FeaturePage> = {}) => ({ id: 'ft-1', closed: null, spec: null, ...over }) as FeaturePage;

test('a new feature sends only what was filled in, so the tracker keeps its defaults', () => {
  assert.deepEqual(newFeatureRequest(form()), { request: { path: '/v1/work/features', body: { title: 'Retention windows', source: 'github', repo: 'GetFelix/felix', owner: 'ana' } } });
  const full = newFeatureRequest(form({ title: '  Windows  ', repo: ' o/r ', upstream: ' o/r#12 ', items: '120', depth: '5' }));
  assert.deepEqual(full, { request: { path: '/v1/work/features', body: { title: 'Windows', source: 'github', repo: 'o/r', owner: 'ana', upstream: 'o/r#12', items: 120, max_depth: 5 } } });
});

test('a new feature names the first bad field', () => {
  const bad = (over: Partial<NewFeatureForm>) => {
    const r = newFeatureRequest(form(over));
    return isInvalid(r) ? r.field : 'ok';
  };
  assert.equal(bad({ title: '   ' }), 'title');
  assert.equal(bad({ title: 'x'.repeat(4097) }), 'title');
  assert.equal(bad({ source: '' }), 'source');
  assert.equal(bad({ repo: 'felix' }), 'repo');
  assert.equal(bad({ repo: 'a/b/c' }), 'repo');
  assert.equal(bad({ repo: 'a b/c' }), 'repo');
  assert.equal(bad({ owner: ' ' }), 'owner');
  assert.equal(bad({ owner: 'two words' }), 'owner');
  assert.equal(bad({ upstream: '  ' }), 'upstream');
  assert.equal(bad({ upstream: 'x'.repeat(257) }), 'upstream');
  assert.equal(bad({ items: '201' }), 'items');
  assert.equal(bad({ items: '0' }), 'items');
  assert.equal(bad({ items: '1.5' }), 'items');
  assert.equal(bad({ depth: '7' }), 'depth');
  assert.equal(bad({ items: '200', depth: '6' }), 'ok', 'the tracker’s ceilings are allowed');
});

test('a repo is OWNER/NAME, and a GitLab project may sit in subgroups', () => {
  assert.equal(repoProblem('github', 'GetFelix/felix'), null);
  assert.equal(repoProblem('github', 'GetFelix'), 'The repo is OWNER/NAME, with no spaces.');
  assert.equal(repoProblem('github', ''), 'Write the repo.');
  assert.equal(repoProblem('github', 'a/..'), 'The repo is OWNER/NAME, with no spaces.');
  assert.equal(repoProblem('gitlab', 'group/sub/project'), null);
  assert.match(repoProblem('github', `a/${'b'.repeat(256)}`) ?? '', /at most 256/);
});

test('only GitHub and GitLab repos are held to a shape; other vendors get the tracker’s own checks', () => {
  assert.equal(repoProblem('jira', 'site/PROJ/extra'), null);
  assert.equal(repoProblem('ado', 'organization'), null);
  assert.equal(repoProblem('jira', ' '), 'Write the repo.');
  assert.match(repoProblem('jira', 'x'.repeat(257)) ?? '', /at most 256/);
  assert.equal(repoProblem('github', 'a/b/c'), 'The repo is OWNER/NAME, with no spaces.');
  assert.equal(repoProblem('gitlab', 'group'), 'The repo is GROUP/PROJECT, with no spaces.');
  assert.equal((newFeatureRequest(form({ source: 'jira', repo: 'site/PROJ/extra' })) as { request: unknown }).request !== undefined, true);
});

test('one key per dialog opening is sent with every create, so a retry is the same request', () => {
  const key = newRequestKey();
  assert.match(key, /^[A-Za-z0-9_-]{1,64}$/, 'the tracker takes letters, digits, - and _');
  assert.notEqual(newRequestKey(), key);
  const first = newFeatureRequest(form(), key);
  const again = newFeatureRequest(form(), key);
  assert.deepEqual(first, again);
  assert.equal((first as { request: { body: { request_key: string } } }).request.body.request_key, key);
  assert.equal('request_key' in (newFeatureRequest(form()) as { request: { body: object } }).request.body, false);
});

test('an error is tied to its field and untied once fixed', () => {
  assert.equal(describedBy('hint', 'err', true), 'hint err');
  assert.equal(describedBy('hint err', 'err', true), 'hint err');
  assert.equal(describedBy('hint err', 'err', false), 'hint');
  assert.equal(describedBy(null, 'err', false), '');
  assert.equal(refusedField('not_member'), 'owner');
  assert.equal(refusedField('budget_not_raised'), 'items');
  assert.equal(refusedField('something_else'), null);
});

test('the create right is read again after an error, a minute, or a new person, and never kept as an error for good', () => {
  assert.equal(rightNeedsRead(null, 'ana', 0), true);
  const ok = rightAfter(null, 'ana', { create: true, role: 'triager' }, 1000);
  assert.equal(rightNeedsRead(ok, 'ana', 1000 + RIGHT_TTL_MS - 1), false);
  assert.equal(rightNeedsRead(ok, 'ana', 1000 + RIGHT_TTL_MS), true, 'a role change is picked up');
  assert.equal(rightNeedsRead(ok, 'lee', 1001), true, 'another person is read at once');
  const bad = rightAfter(null, 'ana', 'No answer', 1000);
  assert.equal(rightNeedsRead(bad, 'ana', 1001), false, 'not in a tight loop');
  assert.equal(rightNeedsRead(bad, 'ana', 1000 + rightBackoff(1)), true, 'an error is tried again');
  const worse = rightAfter(bad, 'ana', 'No answer', 5000);
  assert.equal(worse.fails, 2);
  assert.ok(rightBackoff(2) > rightBackoff(1) && rightBackoff(99) === 60_000);
  assert.equal(rightAfter(worse, 'ana', { create: false, role: 'viewer' }, 9000).fails, 0, 'success resets the backoff');
  assert.equal(rightNeedsRead({ person: 'ana', got: null, at: 0, fails: 0 }, 'ana', 1e9), false, 'a read in flight is left alone');
});

test('the id of the created feature is the answer’s item', () => {
  assert.equal(createdId({ item: 'ft-9', offset: 4 }), 'ft-9');
  assert.equal(createdId({}), null);
  assert.equal(createdId(null), null);
});

test('link spec sends repo and path, and refuses a path that is not inside the repo', () => {
  assert.deepEqual(linkSpecRequest('ft-1', 'github', 'o/r', ' docs/spec.md '), { request: { path: '/v1/work/features/spec/link', body: { feature: 'ft-1', repo: 'o/r', path: 'docs/spec.md' } } });
  assert.deepEqual(linkSpecRequest('ft-1', 'github', 'o', 'a.md'), { field: 'repo', problem: 'The repo is OWNER/NAME, with no spaces.' });
  assert.equal((linkSpecRequest('ft-1', 'github', 'o/r', '') as { field: string }).field, 'path');
  assert.equal((linkSpecRequest('ft-1', 'github', 'o/r', '/docs/a.md') as { field: string }).field, 'path');
});

test('change owner sends the new owner and refuses the current one', () => {
  assert.deepEqual(ownerRequest('ft-1', ' lee ', 'ana'), { request: { path: '/v1/work/features/owner', body: { feature: 'ft-1', owner: 'lee' } } });
  assert.equal((ownerRequest('ft-1', 'ana', 'ana') as { problem: string }).problem, 'ana already owns this feature.');
  assert.equal((ownerRequest('ft-1', '', 'ana') as { field: string }).field, 'owner');
});

test('raise budget needs one number, and sends only the ones given', () => {
  assert.deepEqual(budgetRequest('ft-1', '100', ''), { request: { path: '/v1/work/features/budget', body: { feature: 'ft-1', items: 100 } } });
  assert.deepEqual(budgetRequest('ft-1', '', '6'), { request: { path: '/v1/work/features/budget', body: { feature: 'ft-1', max_depth: 6 } } });
  assert.deepEqual(budgetRequest('ft-1', '80', '5'), { request: { path: '/v1/work/features/budget', body: { feature: 'ft-1', items: 80, max_depth: 5 } } });
  assert.equal((budgetRequest('ft-1', '', '') as { problem: string }).problem, 'Give a new item count, a new depth, or both.');
  assert.equal((budgetRequest('ft-1', '201', '') as { field: string }).field, 'items');
  assert.equal((budgetRequest('ft-1', '', '7') as { field: string }).field, 'depth');
});

test('the sources answer gives each vendor once with its repos', () => {
  const got = parseSources({ sources: [{ source: 'github:o/a', vendor: 'github' }, { source: 'jira:site/OPS' }, { source: 'github:o/b', vendor: 'github' }, { nope: 1 }], next: 'jira:site/OPS' });
  assert.deepEqual(got, { rows: [{ source: 'github:o/a', vendor: 'github' }, { source: 'jira:site/OPS', vendor: 'jira' }, { source: 'github:o/b', vendor: 'github' }], next: 'jira:site/OPS' });
  assert.deepEqual(sourceChoices(got!.rows), { vendors: ['github', 'jira'], repos: { github: ['o/a', 'o/b'], jira: ['site/OPS'] } });
  assert.equal(parseSources({}), null);
});

test('the create right comes from the tracker’s answer and a silent tracker gives none', () => {
  assert.deepEqual(parseCreateRight({ features: [], create: true, role: 'triager' }), { create: true, role: 'triager' });
  assert.deepEqual(parseCreateRight({ create: false }), { create: false, role: null });
  assert.equal(parseCreateRight({ features: [] }), null);
});

test('the list says who can create a feature unless the person may', () => {
  assert.equal(createNotice(true, { create: true, role: 'triager' }), null);
  assert.match(createNotice(true, { create: false, role: 'reviewer' })!, /Only a triager or above can create a feature/);
  assert.match(createNotice(false, null)!, /Sign in/);
  assert.equal(createNotice(true, null), 'Checking what you may do.');
  assert.match(createNotice(true, 'No answer')!, /Could not read what you may do: No answer/);
});

test('the forms follow the tracker’s checks: deciders link, owners and admins raise, admins change the owner', () => {
  const p = page();
  const on = (v: Viewer | null, signedIn = true) => {
    const c = formControls(p, ctx(v, signedIn));
    return [c.linkSpec.enabled, c.owner.enabled, c.budget.enabled];
  };
  assert.deepEqual(on(viewer({ decide: true })), [true, false, false], 'a decider only links the spec');
  assert.deepEqual(on(viewer({ role: 'triager', owner: true, decide: true, close: true })), [true, false, true], 'the owner links and raises but does not hand the feature on');
  assert.deepEqual(on(viewer({ role: 'admin', decide: true, close: true })), [true, true, true]);
  assert.deepEqual(on(viewer({ role: 'org_admin', decide: true, close: true })), [true, true, true]);
  assert.deepEqual(on(viewer({ role: 'reviewer' })), [false, false, false]);
  assert.deepEqual(on(null, false), [false, false, false]);
  assert.equal(formControls(p, ctx(viewer({ decide: true }), false)).linkSpec.reason, 'Sign in to act.');
  assert.equal(formControls(p, ctx(viewer())).owner.reason, 'Only an admin can change the owner.');
  assert.equal(formControls(p, ctx(viewer())).budget.reason, 'Only the owner or an admin can do this.');
  const closed = formControls(page({ closed: { by: 'ana', at: 1 } }), ctx(viewer({ role: 'admin', decide: true, close: true })));
  assert.deepEqual([closed.linkSpec.reason, closed.owner.reason, closed.budget.reason], ['This feature is closed.', 'This feature is closed.', 'This feature is closed.']);
});

test('Publish without a linked spec says to link one, and is left alone otherwise', () => {
  const on = { enabled: true, reason: '' };
  assert.deepEqual(publishControl(on, page()), { enabled: false, reason: 'Link the spec file first. Publish needs one.' });
  assert.deepEqual(publishControl(on, page({ spec: { repo: 'o/r', path: 'a.md', at: 1 } })), on);
  const off = { enabled: false, reason: 'Only the owner or a decider can do this.' };
  assert.deepEqual(publishControl(off, page()), off, 'the role reason comes first');
});

test('the owner suggestions are the viewer first, then the people the log names, once each', () => {
  assert.deepEqual(knownPeople('ana', ['lee', 'ana'], ['kim', 'lee', '']), ['ana', 'lee', 'kim']);
  assert.deepEqual(knownPeople(null, [], []), []);
});
