// What the Sources view says when the person cannot use it, so a sign-in that
// cannot change the outcome is never offered.
import type { TrackerState } from './state.ts';
import type { Outcome } from './writes.ts';

export type SourcesAccess =
  | { kind: 'signed-out' }
  | { kind: 'checking' }
  | { kind: 'refused'; reason: string }
  | { kind: 'no-team'; person: string }
  | { kind: 'ready' };

/** The team a sign-in works in: the one the page named, else the person's first. Both sign-in paths use it. */
export function pickTeam(named: string | null | undefined, teams: string[]): string | null {
  return named ?? teams[0] ?? null;
}

/** Whether the Sources view can call the tracker: a sign-in, and a team to ask. */
export function sourcesAccess(state: TrackerState, hasTracker: boolean, team: string | null): SourcesAccess {
  if (state.kind === 'checking') return { kind: 'checking' };
  if (state.kind === 'refused') return { kind: 'refused', reason: state.reason };
  if (state.kind !== 'signed-in' || !hasTracker) return { kind: 'signed-out' };
  return team === null ? { kind: 'no-team', person: state.person } : { kind: 'ready' };
}

export function accessMessage(a: SourcesAccess): string {
  if (a.kind === 'checking') return 'Checking sign-in...';
  if (a.kind === 'refused') return a.reason;
  if (a.kind === 'signed-out') return 'Sign in to the tracker to manage sources.';
  if (a.kind === 'no-team') return `You're signed in as ${a.person} but not a member of any team. Ask an org admin to add you to one.`;
  return '';
}

/** Why the tracker refused a Sources call, in words that say what to change. */
export function refusalMessage(o: Outcome): string {
  if (o.status === 'refused') {
    if (o.why === 'org_admin_required') return 'Only an org admin can do this.';
    if (o.why === 'team_admin_required') return 'Managing sources needs team admin. Ask an org admin for the role.';
    if (o.why === 'not_a_team_person') return "You're signed in but not a member of this team. Ask an org admin to add you.";
    if (o.why === 'config_conflict') return "This team's sources are managed by an ingest.json file. Take the rules out of it, or run the worker with a group and no rules.";
    if (o.why === 'teams_off') return 'This tracker runs without teams, so it has no sources. The operator turns them on with KBL_ORG_NAMESPACE.';
    return o.reason;
  }
  return o.status === 'failed' ? o.reason : '';
}
