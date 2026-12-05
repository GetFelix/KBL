// Reads the features from the fold for the views that show them, and nothing for the ones that do not.
import { parsePage, parseRows, type FeaturePage, type FeatureRow } from './features.ts';
import { parseGraph, type FeatureGraph } from './feature-graph.ts';
import type { ViewState } from './state.ts';

/** The part of the fold a feature read uses. */
export interface FeatureSource {
  featureCount(): number;
  featuresJson(): string;
  featureJson(id: string): string;
  featureGraphJson(id: string): string;
}

/** What a feature read hands the store. A missing field is "unchanged". */
export interface FeatureRead {
  count: number;
  features?: FeatureRow[];
  page?: FeaturePage | null;
  graph?: FeatureGraph | null;
}

/** Home lists features only for a signed-in person: they are the ones that need that person. */
export const homeShowsFeatures = (s: Pick<ViewState, 'view' | 'tracker'>): boolean => s.view === 'home' && s.tracker.kind === 'signed-in';

/**
 * What the screen needs now. The rows are the Features list and the palette's "Go to feature" entries and, for a
 * signed-in person, Home's feature lights; the page is the open feature. Anywhere else only the count (for the sidebar) is read, and it is a lookup.
 */
export const featureNeeds = (s: Pick<ViewState, 'view' | 'feature' | 'tracker'> & Partial<Pick<ViewState, 'graph'>>, paletteOpen: boolean) => ({
  rows: s.view === 'features' || paletteOpen || homeShowsFeatures(s),
  page: s.view === 'features' && s.feature !== null,
  // The graph is laid out only while its tab is open.
  graph: s.view === 'features' && s.feature !== null && s.graph?.tab === 'graph',
});

/**
 * A reader over `source`. Its text is parsed only when it changed, so a record about something else hands the
 * store the same rows and redraws nothing. `force` reads the rows for a palette that is about to open.
 */
export function featureReader(source: FeatureSource, current: () => Pick<ViewState, 'view' | 'feature' | 'tracker'> & Partial<Pick<ViewState, 'graph'>>, paletteOpen: () => boolean, emit: (r: FeatureRead) => void) {
  let rowsRead: { json: string; rows: FeatureRow[] } = { json: '', rows: [] };
  let pageRead: { id: string; json: string; page: FeaturePage | null } | null = null;
  let graphRead: { id: string; json: string; graph: FeatureGraph | null } | null = null;
  let lastCount = -1;
  return (force = false) => {
    const s = current();
    const need = featureNeeds(s, paletteOpen() || force);
    const count = source.featureCount();
    let features: FeatureRow[] | undefined;
    if (need.rows) {
      if (count > 0) {
        const json = source.featuresJson();
        if (json !== rowsRead.json) rowsRead = { json, rows: parseRows(json) };
        features = rowsRead.rows;
      } else if (rowsRead.rows.length) {
        rowsRead = { json: '', rows: [] };
        features = rowsRead.rows;
      }
    }
    let page: FeaturePage | null | undefined;
    if (need.page && s.feature) {
      const json = source.featureJson(s.feature);
      if (!pageRead || pageRead.id !== s.feature || pageRead.json !== json) pageRead = { id: s.feature, json, page: parsePage(json) };
      page = pageRead.page;
    }
    let graph: FeatureGraph | null | undefined;
    if (need.graph && s.feature) {
      const json = source.featureGraphJson(s.feature);
      if (!graphRead || graphRead.id !== s.feature || graphRead.json !== json) graphRead = { id: s.feature, json, graph: parseGraph(json) };
      graph = graphRead.graph;
    }
    // A count that did not move and nothing read: the store already has it all.
    if (count === lastCount && features === undefined && page === undefined && graph === undefined) return;
    lastCount = count;
    emit({ count, features, page, graph });
  };
}
