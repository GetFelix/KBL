// Filters, the view in the address, and saved views. Filters only offer values the
// log recorded, so a facet nobody recorded has nothing to pick and is not shown.
import type { ItemRow } from './fold.ts';
import { defaultGroup, isGroupBy } from './group-by.ts';
import { stageLabel } from './stages.ts';

export const FACETS = [
  ['source', 'Source'],
  ['tier', 'Tier'],
  ['repo', 'Repo'],
  ['stage', 'Stage'],
] as const;

export type Facet = (typeof FACETS)[number][0];

/** One value per facet; a missing facet matches everything. */
export type Filters = Partial<Record<Facet, string>>;

export type Layout = 'list' | 'board';

/** Which items are shown: the home overview, all of them, only the ones a link holds back, or what needs the viewer. `features` lists no items: it is the feature spaces. */
export type View = 'home' | 'all' | 'blocked' | 'inbox' | 'features';

/** Everything a link or a saved view restores. */
export interface ViewSpec {
  view: View;
  layout: Layout;
  query: string;
  filters: Filters;
  /** What the list groups by; absent is the view's default (see `defaultGroup`). */
  group?: string;
}

export interface SavedView {
  name: string;
  /** The view as a query string, from `encodeView`. */
  search: string;
}

/** An item's recorded value for a facet, as text, or null when nothing was recorded. */
export function valueOf(item: ItemRow, facet: Facet): string | null {
  const v = item[facet];
  return v === null || v === undefined || v === '' ? null : String(v);
}

/**
 * The recorded values of each facet, sorted, with how many items have them under the
 * other active filters (so a count is what picking that value would show). Every
 * recorded value is offered, even at 0. Facets nobody recorded are left out.
 */
export function facets(items: readonly ItemRow[], filters: Filters = {}): { facet: Facet; label: string; values: [string, number][] }[] {
  return FACETS.flatMap(([facet, label]) => {
    const counts = new Map<string, number>();
    for (const i of items) {
      const v = valueOf(i, facet);
      if (v !== null && !counts.has(v)) counts.set(v, 0);
    }
    for (const i of applyFilters(items, setFilter(filters, facet, null))) {
      const v = valueOf(i, facet);
      if (v !== null) counts.set(v, (counts.get(v) ?? 0) + 1);
    }
    const values = [...counts.entries()].sort(([a], [b]) => a.localeCompare(b, undefined, { numeric: true }));
    return values.length ? [{ facet, label, values }] : [];
  });
}

export function applyFilters(items: readonly ItemRow[], f: Filters): ItemRow[] {
  const active = FACETS.filter(([k]) => f[k] !== undefined);
  if (active.length === 0) return [...items];
  return items.filter((i) => active.every(([k]) => valueOf(i, k) === f[k]));
}

export function activeCount(f: Filters): number {
  return FACETS.filter(([k]) => f[k] !== undefined).length;
}

/** A facet value as a person reads it: a stage by its name, anything else as recorded. */
export function facetValueLabel(facet: Facet, value: string): string {
  return facet === 'stage' ? stageLabel(value) : value;
}

/** The active filters in words, such as `Source github, Tier 1`, or empty. */
export function summary(f: Filters): string {
  return FACETS.filter(([k]) => f[k] !== undefined)
    .map(([k, label]) => `${label} ${facetValueLabel(k, f[k]!)}`)
    .join(', ');
}

export function setFilter(f: Filters, facet: Facet, value: string | null): Filters {
  const next = { ...f };
  if (value === null) delete next[facet];
  else next[facet] = value;
  return next;
}

const PARAMS = { view: 'view', layout: 'layout', query: 'q', group: 'group' } as const;

/** True when the query string asks the list for something: a layout, a search, a grouping or a filter. */
function listParams(q: URLSearchParams): boolean {
  return [PARAMS.layout, PARAMS.query, PARAMS.group, ...FACETS.map(([k]) => k)].some((k) => q.get(k));
}

/**
 * Reads the view from a query string. A bare address is Home. All work was once the bare
 * address, so an address with no view that asks the list for something (a search, a filter,
 * a layout or a grouping) still opens All work, and so does an unknown view. The board was
 * once `view=board`; links and saved views from then still open it, and the next write moves
 * it to `layout`.
 */
export function decodeView(search: string): ViewSpec {
  const q = new URLSearchParams(search);
  const filters: Filters = {};
  for (const [k] of FACETS) {
    const v = q.get(k);
    if (v) filters[k] = v;
  }
  const view = q.get(PARAMS.view);
  const board = q.get(PARAMS.layout) === 'board' || view === 'board';
  const named = view === 'home' || view === 'blocked' || view === 'inbox' || view === 'features' ? view : view ? 'all' : null;
  const spec: ViewSpec = { view: named ?? (listParams(q) ? 'all' : 'home'), layout: board ? 'board' : 'list', query: q.get(PARAMS.query) ?? '', filters };
  const group = q.get(PARAMS.group);
  // A group this build does not know reads as the default, and the next write drops it.
  if (isGroupBy(group)) spec.group = group;
  return spec;
}

/**
 * Writes the view into `search`, keeping every other parameter. Defaults are left out, so a plain view has a plain
 * address: Home is the bare address, and All work names itself only when nothing else in the address says it.
 */
export function encodeView(search: string, v: ViewSpec): string {
  const q = new URLSearchParams(search);
  const set = (k: string, value: string | undefined) => (value ? q.set(k, value) : q.delete(k));
  // Home reads no list parameters, so it is always the bare address; the list's filters stay in memory for All work.
  // Features reads none either, so it names itself alone.
  if (v.view === 'home' || v.view === 'features') {
    for (const k of [PARAMS.view, PARAMS.layout, PARAMS.query, PARAMS.group, ...FACETS.map(([f]) => f)]) q.delete(k);
    if (v.view === 'features') q.set(PARAMS.view, 'features');
    return q.toString();
  }
  const group = isGroupBy(v.group) && v.group !== defaultGroup(v.view) ? v.group : undefined;
  const asks = v.layout === 'board' || !!v.query || !!group || activeCount(v.filters) > 0;
  set(PARAMS.view, v.view === 'all' ? (asks ? undefined : 'all') : v.view);
  set(PARAMS.layout, v.layout === 'board' ? 'board' : undefined);
  set(PARAMS.query, v.query);
  // The default for the view is left out, so a plain view has a plain address.
  set(PARAMS.group, group);
  for (const [k] of FACETS) set(k, v.filters[k]);
  return q.toString();
}

/** True when two views show the same thing, whatever order their parameters are in. */
export function sameView(a: ViewSpec, b: ViewSpec): boolean {
  return encodeView('', a) === encodeView('', b);
}

/**
 * Saved views from storage, each rewritten to the current address form. Parameters this build does not know are kept
 * as written, so an older tab cannot strip a newer build's. Anything malformed is dropped rather than breaking the page.
 */
export function parseSaved(json: string | null): SavedView[] {
  if (!json) return [];
  try {
    const raw: unknown = JSON.parse(json);
    if (!Array.isArray(raw)) return [];
    return raw.filter(
      (v): v is SavedView => typeof v === 'object' && v !== null && typeof v.name === 'string' && v.name.trim() !== '' && typeof v.search === 'string',
    ).map((v) => ({ name: v.name, search: encodeView(v.search, decodeView(v.search)) }));
  } catch {
    return [];
  }
}

/** Why `name` cannot name a view in `list`, or null. `editing` is the view being renamed, which may keep its own name. */
export function nameProblem(list: readonly SavedView[], name: string, editing: string | null = null): string | null {
  const n = name.trim();
  if (!n) return 'Give the view a name.';
  if (list.some((v) => v.name !== editing && v.name.toLowerCase() === n.toLowerCase())) {
    return `A view is already called “${n}”. Pick another name, or edit that view.`;
  }
  return null;
}

/** Adds `view` as `name`, or returns why not. A name another view has (ignoring case) is refused, so nothing is lost silently. */
export function saveView(list: readonly SavedView[], name: string, view: ViewSpec): SavedView[] | string {
  return nameProblem(list, name) ?? [...list, { name: name.trim(), search: encodeView('', view) }];
}

/** Renames a view, or returns why not: an empty or taken name, or a view another tab deleted. */
export function renameView(list: readonly SavedView[], from: string, to: string): SavedView[] | string {
  if (!list.some((v) => v.name === from)) return `“${from}” was deleted, perhaps in another tab.`;
  const problem = nameProblem(list, to, from);
  if (problem) return problem;
  return list.map((v) => (v.name === from ? { ...v, name: to.trim() } : v));
}

export function deleteView(list: readonly SavedView[], name: string): SavedView[] {
  return list.filter((v) => v.name !== name);
}
