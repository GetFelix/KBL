// The tracker calls a feature view makes with the viewer's token, so a refused token signs out on a read as it does on a write.
import { featureGet, featureMine, parseMine, parseTrackerPage, type TrackerPage } from './features.ts';
import { parseCreateRight, type CreateRight } from './feature-forms.ts';
import { plain } from './plain-text.ts';
import type { Outcome, Request } from './writes.ts';

/** The tracker's side of a feature call. */
export interface FeatureApi {
  feature(req: Request): Promise<{ outcome: Outcome; body: unknown }>;
}

/**
 * Feature writes and reads through whichever tracker is signed in. A token the tracker refuses calls `signOut`
 * with its reason, unless the person has signed in again since; a role refusal does not.
 */
export function featureCalls(current: () => FeatureApi | null, signOut: (reason: string) => void) {
  const send = async (req: Request): Promise<{ outcome: Outcome; body: unknown }> => {
    const t = current();
    if (!t) return { outcome: { status: 'failed', reason: 'Not signed in to the tracker.' }, body: null };
    const r = await t.feature(req);
    if (r.outcome.status === 'refused' && r.outcome.signedOut && t === current()) signOut(r.outcome.reason);
    return r;
  };
  /** What the tracker says this person may do on `feature`, or why it could not say. */
  const read = async (feature: string): Promise<TrackerPage | string> => {
    const r = await send(featureGet(feature));
    if (r.outcome.status !== 'ok') return plain(r.outcome.reason);
    return parseTrackerPage(r.body) ?? 'The tracker answered with a page this build does not read. Reload the page.';
  };
  /** The features this person owns, holds work under or may decide, or why the tracker could not say. */
  const mine = async (): Promise<{ ids: string[]; truncated: boolean } | string> => {
    const r = await send(featureMine());
    if (r.outcome.status !== 'ok') return plain(r.outcome.reason);
    return parseMine(r.body) ?? 'The tracker answered with a list this build does not read. Reload the page.';
  };
  /** Whether this person may create a feature, from the same tracker call, or why it could not say. */
  const createRight = async (): Promise<CreateRight | string> => {
    const r = await send(featureMine());
    if (r.outcome.status !== 'ok') return plain(r.outcome.reason);
    return parseCreateRight(r.body) ?? 'The tracker did not say. Reload the page.';
  };
  return { send, read, mine, createRight };
}
