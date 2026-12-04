// What the Sources view says when the person cannot use it, so a sign-in that
// cannot change the outcome is never offered.
import type { Outcome } from './writes.ts';

export type SourcesAccess = { kind: 'signed-out' } | { kind: 'no-team'; person: string } | { kind: 'ready' };

/** The team a sign-in works in: the one the page named, else the person's first. Both sign-in paths use it. */
export function pickTeam(named: string | null | undefined, teams: string[]): string | null {
  return named ?? teams[0] ?? null;
}

/** Whether the Sources view can call the tracker: a sign-in, and a team to ask. */
export function sourcesAccess(person: string | null, team: string | null): SourcesAccess {
  if (person === null) return { kind: 'signed-out' };
  return team === null ? { kind: 'no-team', person } : { kind: 'ready' };
}

export function accessMessage(a: SourcesAccess): string {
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
    if (o.why === 'teams_off') return 'This tracker runs without teams, so it has no sources. The operator turns them on with KBL_ORG_NAMESPACE.';
    return o.reason;
  }
  return o.status === 'failed' ? o.reason : '';
}
