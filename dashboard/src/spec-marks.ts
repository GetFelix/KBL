// The modeler views (docs/design/spec-editor.md#modeler-views): the margin of a Markdown text, with the decisions each
// section's `<!-- kbl: D3 D5 -->` marker names, the decisions no section names, the open proposals at the section they
// name, and the diff of two published spec commits. The sections and markers come from the core's walk through wasm,
// the same one ingest's summary is built from, so the margin's coverage is the fold's `covers`. Nothing here writes:
// a marker is added as a text edit in the editor, and accept and reject are the feature page's own buttons.
// This file holds only what is pure, so it is tested in node with the wasm built for node.
import {
  chainOf,
  isOpen,
  proposalRows,
  replacedBy,
  type ControlContext,
  type FeaturePage,
  type ProposalRow,
  type Ruling,
} from './features.ts';

/** The core's modeler functions, as wasm exports them: each takes text and returns JSON text. */
export interface SpecCore {
  spec_outline(text: string): string;
  spec_cover(text: string, section: string, n: number): string;
  spec_diff(old: string, next: string): string;
}

export interface OutlineSection {
  slug: string;
  title: string;
  level: number;
  /** The heading's line, from 1. */
  line: number;
  /** The decisions named by markers from this heading to the next one. */
  covers: number[];
  /** Whether a marker line sits right under the heading. */
  marker: boolean;
}

export interface Outline {
  sections: OutlineSection[];
  /** The decisions named by markers above the first heading. */
  before: number[];
  /** Every decision the markers name: what ingest's summary will say the text covers. */
  covers: number[];
}

const EMPTY: Outline = { sections: [], before: [], covers: [] };

/** The text's outline, or an empty one for an answer this build does not read. */
export function readOutline(core: SpecCore, text: string): Outline {
  try {
    const o = JSON.parse(core.spec_outline(text)) as Partial<Outline> | null;
    if (!o || !Array.isArray(o.sections) || !Array.isArray(o.covers)) return EMPTY;
    return { sections: o.sections, before: Array.isArray(o.before) ? o.before : [], covers: o.covers };
  } catch {
    return EMPTY;
  }
}

/** The replacement that names decision `n` under the heading `section`, in UTF-16 offsets, or why it cannot. */
export function coverEdit(core: SpecCore, text: string, section: string, n: number): { start: number; end: number; text: string } | { error: string } {
  try {
    const r = JSON.parse(core.spec_cover(text, section, n)) as { start?: unknown; end?: unknown; text?: unknown; error?: unknown };
    if (typeof r.error === 'string') return { error: r.error };
    if (typeof r.start === 'number' && typeof r.end === 'number' && typeof r.text === 'string') return { start: r.start, end: r.end, text: r.text };
  } catch {
    // Read below as a refusal.
  }
  return { error: 'The marker could not be added. Type it under the heading instead.' };
}

/** The section the caret is in: the last heading at or above `line`, or null above the first. */
export function sectionAt(o: Outline, line: number): OutlineSection | null {
  let at: OutlineSection | null = null;
  for (const s of o.sections) {
    if (s.line > line) break;
    at = s;
  }
  return at;
}

/** A decision a marker names, as the margin words it. */
export interface MarginRuling {
  n: number;
  /** The decision's title, or null for a number this feature has no decision for. */
  title: string | null;
  current: boolean;
  /** Its place in the supersede chain, in words: what it replaced and what replaced it. */
  chain: string;
}

export interface MarginSection extends OutlineSection {
  rulings: MarginRuling[];
  /** Open proposals that name this section. */
  proposals: ProposalRow[];
}

export interface Margin {
  sections: MarginSection[];
  /** Decisions named above the first heading. */
  before: MarginRuling[];
  /** Current decisions no marker in the text names. Publishing this text would not cover them. */
  flagged: MarginRuling[];
  /** Open proposals with no section, or one this text does not have. */
  unplaced: { row: ProposalRow; named: string | null }[];
  /** Whether proposals are placed here: only in the feature's own spec file. */
  proposals: boolean;
}

/** What replaced a decision and what it replaced, from the fold's own `supersedes` and `superseded_by`. */
export function chainText(rulings: readonly Ruling[], n: number): string {
  const r = rulings.find((x) => x.n === n);
  if (!r) return 'No decision of this feature has this number. Publish refuses it.';
  const older = chainOf(rulings, n).slice(1).map((x) => `D${x.n}`);
  const parts: string[] = [];
  if (older.length) parts.push(`replaces ${older.join(', then ')}`);
  const newer = replacedBy(rulings, r);
  if (newer) parts.push(`replaced by D${newer.n}, which is current`);
  return parts.join('; ');
}

function marginRuling(page: FeaturePage | null, n: number): MarginRuling {
  const rulings = page?.rulings ?? [];
  const r = rulings.find((x) => x.n === n);
  return { n, title: r?.title ?? null, current: !!r && !r.superseded_by, chain: page ? chainText(rulings, n) : '' };
}

/**
 * The margin of a Markdown text: each section with the decisions its markers name, the current decisions no marker
 * names, and, in the feature's spec file, the open proposals at the section they name. `page` is the fold's feature
 * page; without it the margin lists the markers alone.
 */
export function margin(o: Outline, page: FeaturePage | null, ctx: ControlContext, isSpec: boolean): Margin {
  const named = new Set(o.covers);
  const rows = page && isSpec ? proposalRows(page, ctx).filter((r) => isOpen(r.proposal)) : [];
  const slugs = new Set(o.sections.map((s) => s.slug));
  const placed = (slug: string) => rows.filter((r) => r.proposal.section === slug);
  return {
    sections: o.sections.map((s) => ({ ...s, rulings: s.covers.map((n) => marginRuling(page, n)), proposals: placed(s.slug) })),
    before: o.before.map((n) => marginRuling(page, n)),
    flagged: (page?.current ?? []).filter((n) => !named.has(n)).map((n) => marginRuling(page, n)),
    unplaced: rows.filter((r) => !r.proposal.section || !slugs.has(r.proposal.section)).map((row) => ({ row, named: row.proposal.section ?? null })),
    proposals: isSpec && !!page,
  };
}

/** Whether a linked doc is the file the feature's spec link names: only its margin places proposals. */
export const isSpecFile = (page: Pick<FeaturePage, 'spec'> | null, d: { repo: string; path: string }): boolean =>
  !!page?.spec && page.spec.repo === d.repo && page.spec.path === d.path;

/** The decisions a marker names, as a short list: `D3, D5`. */
export const decisionList = (ns: readonly number[]): string => ns.map((n) => `D${n}`).join(', ');

// The diff of two published commits ---------------------------------------------------------------------------------

export type Change = 'same' | 'added' | 'removed';
export interface DiffLine { change: Change; old?: number; new?: number; text: string }
export interface Hunk { section?: string; brought: number[]; dropped: number[]; lines: DiffLine[] }
export interface SpecDiff {
  hunks: Hunk[];
  brought: number[];
  dropped: number[];
  added: number;
  removed: number;
  omitted: number;
  too_large: boolean;
}

/** The line diff of two texts with the decisions each change brings in or drops, or null for an answer this build does not read. */
export function readDiff(core: SpecCore, old: string, next: string): SpecDiff | null {
  try {
    const d = JSON.parse(core.spec_diff(old, next)) as SpecDiff | null;
    return d && Array.isArray(d.hunks) && Array.isArray(d.brought) ? d : null;
  } catch {
    return null;
  }
}

/** The tracker's stored copy of a published commit (`/v1/work/features/spec/copy`). */
export const specCopyRequest = (feature: string, commit: string) => ({ path: '/v1/work/features/spec/copy', body: { feature, commit } });

/** The text of a copy the tracker answered with, or null for a body this build does not read. */
export function parseCopy(body: unknown, commit: string): string | null {
  const b = body as { commit?: unknown; text?: unknown } | null;
  return b && b.commit === commit && typeof b.text === 'string' ? b.text : null;
}

/** The published commits a diff can compare: those ingest stored a copy of, newest first, once each. */
export function comparable(page: Pick<FeaturePage, 'published'>): { commit: string; covers: number[] }[] {
  const seen = new Set<string>();
  const out: { commit: string; covers: number[] }[] = [];
  for (const p of [...page.published].reverse()) {
    if (!p.digest || seen.has(p.commit)) continue;
    seen.add(p.commit);
    out.push({ commit: p.commit, covers: p.covers ?? [] });
  }
  return out;
}

/** What the published `covers` of two commits differ by: the person's own statement at each publish. */
export function coversChange(old: readonly number[], next: readonly number[]): { brought: number[]; dropped: number[] } {
  return { brought: next.filter((n) => !old.includes(n)), dropped: old.filter((n) => !next.includes(n)) };
}

/** One line summary of a diff, for the polite announcement and the heading. */
export function diffSummary(d: SpecDiff): string {
  if (d.too_large) return 'The two copies differ too much to show line by line.';
  if (!d.added && !d.removed) return 'The two copies have the same text.';
  const lines = (n: number) => `${n} ${n === 1 ? 'line' : 'lines'}`;
  const marks = [d.brought.length ? `markers bring in ${decisionList(d.brought)}` : '', d.dropped.length ? `markers drop ${decisionList(d.dropped)}` : ''].filter(Boolean);
  return `${lines(d.added)} added, ${lines(d.removed)} removed${marks.length ? `; ${marks.join(', ')}` : ''}.`;
}

/**
 * The decisions to tick for a publish of `commit`: the ones the spec file's markers name at that commit, as ingest read
 * them, or null when ingest has not read that commit. The person still confirms them; the fold's rule does not change.
 */
export function markerCovers(page: Pick<FeaturePage, 'spec_read' | 'rulings'>, commit: string | null): number[] | null {
  const read = page.spec_read;
  if (!read || !commit || read.commit !== commit) return null;
  const known = new Set(page.rulings.map((r) => r.n));
  return read.covers.filter((n) => known.has(n));
}

// The split preview -------------------------------------------------------------------------------------------------

export interface BudgetLeft { items_left: number; max_depth: number; cost_left_micros: number }

/** What publishing would do, by the tracker's publish run on the page's own fold (`Folder.publish_preview`). */
export interface PublishPreview {
  refused?: string;
  split_due: boolean;
  split?: string;
  title?: string;
  depth?: number;
  split_refused?: string;
  /** The analysis item the publish opens, from format 31 on the first publish. */
  analysis?: string;
  budget?: BudgetLeft;
  after?: BudgetLeft;
}

export function parsePreview(json: string): PublishPreview | null {
  try {
    const p = JSON.parse(json) as PublishPreview | null;
    return p && typeof p.split_due === 'boolean' ? p : null;
  } catch {
    return null;
  }
}

const dollars = (micros: number) => `$${(micros / 1e6).toFixed(2)}`;

/** What the preview says, in sentences: the refusal, or the split, its depth and what it costs of the budget. */
export function previewLines(p: PublishPreview, refusal: (why: string) => string): string[] {
  if (p.refused) return [`Publish would be refused: ${refusal(p.refused)}`];
  if (!p.split_due) return ['Publishing opens no split: the work is split already. Tick “Split the work again” to open one.'];
  if (p.split_refused) {
    const b = p.budget;
    return [
      'Publishing lands, but the split is refused as over_budget: the feature’s budget cannot pay for it.',
      b ? `Left now: ${b.items_left} items, depth ${b.max_depth}, ${dollars(b.cost_left_micros)}. The owner or an admin can raise it.` : '',
    ].filter(Boolean);
  }
  const lines = [`Publishing opens the split item ${p.split ?? ''}${p.title ? `, “${p.title}”` : ''}, at depth ${p.depth ?? 1}.`];
  if (p.analysis) lines.push(`It also opens the analysis item ${p.analysis}: an agent maps the artifacts and proposes links for you to accept.`);
  if (p.budget && p.after) lines.push(`Budget: ${p.budget.items_left} items left before, ${p.after.items_left} after; ${dollars(p.budget.cost_left_micros)} of cost left.`);
  lines.push('The id is the one it would get now. If another record lands first, the item gets the next one.');
  return lines;
}
