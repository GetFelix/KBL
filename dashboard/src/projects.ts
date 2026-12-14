// The project scope (docs/design/kbl-builds-kbl.md, "Project identity and dashboard state"):
// which project's work the page shows. An item's project comes from the fold (`project` on
// each row, the core's rule), never from the page; this file only filters by it.
import type { BlockedRow, ItemRow } from './fold.ts';
import type { FeatureRow } from './features.ts';

/** The address parameter, beside the view's: `?project=github:getfelix/kbl`. */
export const PROJECT_PARAM = 'project';

/** The scope of the items with no target anywhere in their ancestry. Every project key has a `:`, so this one cannot clash. */
export const UNASSIGNED = 'unassigned';

/** One entry of the Projects list: its key, what to call it and how many open items it has. */
export interface ProjectEntry {
  key: string;
  label: string;
  /** The upstream source, such as `github`, or null for Unassigned. */
  source: string | null;
  open: number;
}

const keyOf = (i: ItemRow): string => i.project ?? UNASSIGNED;
const isOpen = (i: ItemRow): boolean => i.stage !== 'done' && i.stage !== 'closed';

/**
 * Every project the log has an item in, open or not, in key order, with Unassigned last and only when it has open
 * items. The label is the repository as the first item in it names it, so a project shows in the case it is written.
 */
export function projectList(items: readonly ItemRow[]): ProjectEntry[] {
  const by = new Map<string, ProjectEntry>();
  let unassigned = 0;
  for (const i of items) {
    if (!i.project) {
      if (isOpen(i)) unassigned++;
      continue;
    }
    let e = by.get(i.project);
    if (!e) {
      e = { key: i.project, label: i.repo ?? i.project.slice(i.project.indexOf(':') + 1), source: i.source ?? null, open: 0 };
      by.set(i.project, e);
    }
    if (isOpen(i)) e.open++;
  }
  const out = [...by.values()].sort((a, b) => a.key.localeCompare(b.key));
  if (unassigned) out.push({ key: UNASSIGNED, label: 'Unassigned', source: null, open: unassigned });
  return out;
}

/** The items in `project`, or all of them with no project. */
export function scopeItems(items: readonly ItemRow[], project: string | null | undefined): ItemRow[] {
  if (!project) return items.slice();
  return items.filter((i) => keyOf(i) === project);
}

/**
 * The blocked rows of the items in scope. A row keeps every blocker, in whatever project it is, so a KBL item
 * waiting on Felix still says what it waits on; the blocker is not counted as this project's work.
 */
export function scopeBlocked(blocked: readonly BlockedRow[], scoped: readonly ItemRow[]): BlockedRow[] {
  const ids = new Set(scoped.map((i) => i.id));
  return blocked.filter((b) => ids.has(b.id));
}

/**
 * Whether the page can show `project`: no scope, Unassigned, or a project the log has an item in. A link to a
 * project the log does not have shows "Project unavailable", never every project's work. Before the page has
 * read the log, nothing is unavailable yet.
 */
export function projectKnown(items: readonly ItemRow[], project: string | null | undefined, synced: boolean): boolean {
  if (!project || project === UNASSIGNED || !synced) return true;
  return items.some((i) => i.project === project);
}

/** Reads the scope from a query string: a project key, or null for every project. */
export function projectFromAddress(search: string): string | null {
  const v = new URLSearchParams(search).get(PROJECT_PARAM);
  return v ? v.toLowerCase() : null;
}

/** Writes the scope into a query string, keeping every other parameter. */
export function projectToAddress(search: string, project: string | null | undefined): string {
  const q = new URLSearchParams(search);
  if (project) q.set(PROJECT_PARAM, project);
  else q.delete(PROJECT_PARAM);
  return q.toString();
}

/** What to call the scope in a heading: the project's repository, Unassigned, or All projects. */
export function scopeLabel(list: readonly ProjectEntry[], project: string | null | undefined): string {
  if (!project) return 'All projects';
  return list.find((p) => p.key === project)?.label ?? project;
}

/** A feature's project, from its own source and repo by the same key the fold gives items, or Unassigned. */
export function featureProject(f: Pick<FeatureRow, 'source' | 'repo'>): string {
  return f.source && f.repo ? `${f.source}:${f.repo}`.toLowerCase() : UNASSIGNED;
}

/** The features of `project`, or all of them with no project. */
export function scopeFeatures(features: readonly FeatureRow[], project: string | null | undefined): FeatureRow[] {
  if (!project) return features.slice();
  return features.filter((f) => featureProject(f) === project);
}
