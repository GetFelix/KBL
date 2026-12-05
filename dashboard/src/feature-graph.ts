// The dependency graph of one feature, as the page reads it: the fold's layout and readings (wasm `feature_graph_json`),
// the filters, the collapse of finished work, the list form and the words for each wait. No DOM. Layout, critical
// path, chains and ready order are decided in kbl-core; nothing here recomputes them.
import { plainDeep } from './plain-text.ts';

/** What a node's status is called. The fold's stage, with `failed` and `stale` told apart. */
export type GraphStatus = 'ready' | 'held' | 'blocked' | 'done' | 'closed' | 'stale' | 'failed' | 'needs_you' | 'in_review' | 'triage' | 'proposed';

export interface GraphNode {
  id: string;
  title: string;
  stage: string | null;
  stale: boolean;
  holder: string | null;
  needs: string | null;
  /** On a dependency cycle, which the layout leaves out. */
  cycle: boolean;
  /** Only waits, directly or not, on a cycle. */
  behind_cycle: boolean;
  col: number;
  row: number;
  /** Open items it holds back, directly or through others. */
  holds: number;
  critical: boolean;
  /** The open items that must finish first, as far back as the chain goes. */
  chain: string[] | null;
  /** What holds it back now. */
  waits: string[];
  /** What it waits on that is under another feature. */
  outside: string[] | null;
  /** The waits that came from docs and not from `depends on`, each with its reason. */
  waits_derived?: { item: string; reason: string }[];
}

export interface GraphEdge {
  /** The prerequisite. */
  from: string;
  /** The item that waits. */
  to: string;
  kind: 'hard' | 'derived';
  /** Why a derived edge holds `to` back. */
  reason?: string | null;
  /** Who added a hard edge by hand, and why. */
  added_by?: string | null;
  why?: string | null;
  /** Still holds `to` back. */
  held: boolean;
  release: boolean;
}

export interface FeatureGraph {
  id: string;
  columns: number;
  rows: number;
  cyclic: string[];
  behind_cycle: string[];
  critical: string[];
  ready: string[];
  nodes: GraphNode[];
  edges: GraphEdge[];
  edges_omitted: number;
  /** Derived edges that hold nothing: skipped for a cycle or left out over the per-item cap. */
  not_applied?: { from: string; to: string; cycle: boolean; reason: string }[];
  /** Items that both change one doc, with its path. */
  overlaps?: { a: string; b: string; doc: string }[];
}

/** What the page keeps of the graph tab: which tab, which form, the filters and the selected node. All of it is in the address. */
export interface GraphView {
  tab: 'overview' | 'graph' | 'artifacts';
  mode: 'graph' | 'list';
  status?: GraphStatus;
  blocked?: boolean;
  critical?: boolean;
  node?: string;
}

export const NO_GRAPH: GraphView = { tab: 'overview', mode: 'graph' };

export const STATUS_WORDS: Record<GraphStatus, { label: string; glyph: string }> = {
  ready: { label: 'Ready', glyph: '●' },
  held: { label: 'Held', glyph: '‖' },
  blocked: { label: 'Blocked', glyph: '■' },
  done: { label: 'Done', glyph: '✓' },
  closed: { label: 'Closed', glyph: '–' },
  stale: { label: 'Stale', glyph: '↻' },
  failed: { label: 'Failed', glyph: '✗' },
  needs_you: { label: 'Needs you', glyph: '?' },
  in_review: { label: 'In review', glyph: '◐' },
  triage: { label: 'Triage', glyph: '·' },
  proposed: { label: 'Proposed', glyph: '+' },
};

const STATUSES = Object.keys(STATUS_WORDS) as GraphStatus[];
export const isStatus = (s: unknown): s is GraphStatus => typeof s === 'string' && (STATUSES as string[]).includes(s);

/** Most nodes drawn before finished work folds into one node per run of it. */
export const MAX_DRAWN = 80;

export function parseGraph(json: string): FeatureGraph | null {
  try {
    const g: unknown = JSON.parse(json);
    return g && typeof g === 'object' ? plainDeep(g as FeatureGraph) : null;
  } catch {
    return null;
  }
}

/** A node's status: finished work first, then a failed check, a stale one, then the fold's stage. */
export function statusOf(n: Pick<GraphNode, 'stage' | 'stale' | 'needs'>): GraphStatus {
  if (n.stage === 'done') return 'done';
  if (n.stage === 'closed') return 'closed';
  if (n.needs === 'check_failed') return 'failed';
  if (n.stale) return 'stale';
  return isStatus(n.stage) ? n.stage : 'triage';
}

/** Whether the status is finished work. */
export const finished = (s: GraphStatus): boolean => s === 'done' || s === 'closed';

/** The open items an item waits on, in words: "waits for t1, t2" and what is under another feature. */
export function waitText(n: GraphNode): string {
  const parts: string[] = [];
  const derived = new Map<string, string>((n.waits_derived ?? []).map((d): [string, string] => [d.item, d.reason]));
  const hard = n.waits.filter((w) => !derived.has(w));
  if (hard.length) parts.push(`waits for ${hard.join(', ')} (depends on)`);
  for (const [item, reason] of derived) parts.push(`waits for ${item} (derived: ${reason})`);
  if (n.cycle) parts.push('is on a dependency cycle');
  else if (n.behind_cycle) parts.push('waits on a dependency cycle');
  if (n.outside?.length) parts.push(`${n.waits.length ? 'and ' : 'waits for '}${n.outside.join(', ')}, under another feature`);
  return parts.join(' ');
}

/** The sentence a screen reader hears for a node. */
export function nodeLabel(n: GraphNode): string {
  const st = statusOf(n);
  return [
    `${n.id}: ${n.title}`,
    STATUS_WORDS[st].label,
    n.holder ? `held by ${n.holder}` : '',
    waitText(n),
    n.holds ? `holds back ${n.holds}` : '',
    n.critical ? 'on the critical path' : '',
  ].filter(Boolean).join(', ');
}

/** The nodes the filters keep. A status filter and the two switches all must match. */
export function shown(g: FeatureGraph, v: GraphView): GraphNode[] {
  return g.nodes.filter((n) => {
    const st = statusOf(n);
    if (v.status && st !== v.status) return false;
    if (v.blocked && st !== 'blocked') return false;
    if (v.critical && !n.critical) return false;
    return true;
  });
}

/** The statuses some node has, for the filter's choices, in the order of `STATUS_WORDS`. */
export function statusesIn(g: FeatureGraph): GraphStatus[] {
  const have = new Set(g.nodes.map(statusOf));
  return STATUSES.filter((s) => have.has(s));
}

/** The filters in words, or empty. */
export function filterText(v: GraphView): string {
  return [v.status ? `status ${STATUS_WORDS[v.status].label.toLowerCase()}` : '', v.blocked ? 'blocked only' : '', v.critical ? 'critical path only' : ''].filter(Boolean).join(', ');
}

/** What is drawn: nodes (some standing for a run of finished work), the links between them and how many links were left out. */
export interface Drawn {
  nodes: Cell[];
  edges: GraphEdge[];
  omitted: number;
}

export interface Cell {
  id: string;
  col: number;
  row: number;
  /** The node, or null for a run of finished items folded into one. */
  node: GraphNode | null;
  /** The finished items a folded cell stands for, in id order. */
  folded: string[];
}

/**
 * The cells and links to draw for the nodes `keep` leaves. Past `MAX_DRAWN` the finished items fold: each run of
 * finished items that touch one another becomes one cell with a count, unless the person opened it (`opened`).
 */
export function drawn(g: FeatureGraph, keep: readonly GraphNode[], opened: ReadonlySet<string> = new Set()): Drawn {
  const kept = new Set(keep.map((n) => n.id));
  const fold = keep.length > MAX_DRAWN;
  const done = new Set(keep.filter((n) => finished(statusOf(n))).map((n) => n.id));
  // Union the finished items that touch, so a run folds as one.
  const root = new Map<string, string>();
  const find = (x: string): string => {
    let r = x;
    while (root.get(r) !== r) r = root.get(r)!;
    root.set(x, r);
    return r;
  };
  for (const id of done) root.set(id, id);
  for (const e of g.edges) if (done.has(e.from) && done.has(e.to)) root.set(find(e.from), find(e.to));
  const runs = new Map<string, string[]>();
  if (fold) for (const id of [...done].sort()) runs.set(find(id), [...(runs.get(find(id)) ?? []), id]);
  const folding = (id: string): string | null => {
    const run = fold && done.has(id) ? runs.get(find(id)) : undefined;
    return run && !run.some((m) => opened.has(m)) ? `folded:${run[0]}` : null;
  };

  const nodes: Cell[] = [];
  const placed = new Map<string, Cell>();
  for (const n of keep) {
    const f = folding(n.id);
    if (!f) {
      nodes.push({ id: n.id, col: n.col, row: n.row, node: n, folded: [] });
      continue;
    }
    const at = placed.get(f);
    if (at) {
      at.folded.push(n.id);
      if (n.col < at.col || (n.col === at.col && n.row < at.row)) Object.assign(at, { col: n.col, row: n.row });
    } else {
      const cell: Cell = { id: f, col: n.col, row: n.row, node: null, folded: [n.id] };
      placed.set(f, cell);
      nodes.push(cell);
    }
  }
  const at = (id: string) => folding(id) ?? id;
  const seen = new Set<string>();
  const edges: GraphEdge[] = [];
  for (const e of g.edges) {
    if (!kept.has(e.from) || !kept.has(e.to)) continue;
    const from = at(e.from);
    const to = at(e.to);
    if (from === to) continue;
    const key = `${from}>${to}`;
    if (seen.has(key)) continue;
    seen.add(key);
    edges.push({ ...e, from, to });
  }
  return { nodes, edges, omitted: g.edges_omitted };
}

export interface GraphGroup {
  key: 'ready' | 'blocked' | 'held' | 'done' | 'other';
  label: string;
  rows: GraphNode[];
}

/**
 * The list form: Ready first, in the order to start them, then Blocked, Held and Done, and the rest (in review,
 * needs you, stale, failed) under Other so no item is left out. A group with no rows is not listed.
 */
export function listGroups(g: FeatureGraph, keep: readonly GraphNode[]): GraphGroup[] {
  const byId = new Map(keep.map((n) => [n.id, n]));
  const order = new Map(g.ready.map((id, i) => [id, i]));
  const groupOf = (n: GraphNode): GraphGroup['key'] => {
    const st = statusOf(n);
    return st === 'ready' || st === 'blocked' || st === 'held' ? st : finished(st) ? 'done' : 'other';
  };
  const labels: Record<GraphGroup['key'], string> = { ready: 'Ready', blocked: 'Blocked', held: 'Held', done: 'Done', other: 'Other' };
  const groups: GraphGroup[] = (['ready', 'blocked', 'held', 'done', 'other'] as const).map((key) => ({ key, label: labels[key], rows: [] }));
  for (const n of [...byId.values()].sort((a, b) => (order.get(a.id) ?? Infinity) - (order.get(b.id) ?? Infinity) || b.holds - a.holds || a.id.localeCompare(b.id))) {
    groups.find((x) => x.key === groupOf(n))!.rows.push(n);
  }
  return groups.filter((x) => x.rows.length);
}

/** What to say in the list for a ready row: where it stands in the order and what it holds back. */
export function readyText(g: FeatureGraph, n: GraphNode): string {
  const at = g.ready.indexOf(n.id);
  return [at >= 0 ? `start ${at + 1} of ${g.ready.length}` : '', n.critical ? 'on the critical path' : '', n.holds ? `holds back ${n.holds}` : ''].filter(Boolean).join(', ');
}

/** The ids the chain of node `id` covers, itself included: what a selection highlights. */
export function chainOf(g: FeatureGraph, id: string): Set<string> {
  const n = g.nodes.find((x) => x.id === id);
  return new Set(n ? [id, ...(n.chain ?? [])] : []);
}

// The geometry, in pixels. Fixed, so a node does not move when its text changes.
export const BOX = { w: 200, h: 52, gapX: 64, gapY: 18, pad: 16 } as const;

export const cellX = (col: number): number => BOX.pad + col * (BOX.w + BOX.gapX);
export const cellY = (row: number): number => BOX.pad + row * (BOX.h + BOX.gapY);

/** The size of the drawing for the cells shown. */
export function extent(cells: readonly Pick<Cell, 'col' | 'row'>[]): { w: number; h: number } {
  const cols = Math.max(0, ...cells.map((c) => c.col + 1));
  const rows = Math.max(0, ...cells.map((c) => c.row + 1));
  return { w: BOX.pad * 2 + cols * BOX.w + Math.max(0, cols - 1) * BOX.gapX, h: BOX.pad * 2 + rows * BOX.h + Math.max(0, rows - 1) * BOX.gapY };
}

/** The path of a link from the right edge of the prerequisite to the left edge of the item that waits. */
export function edgePath(a: Pick<Cell, 'col' | 'row'>, b: Pick<Cell, 'col' | 'row'>): string {
  const x1 = cellX(a.col) + BOX.w;
  const y1 = cellY(a.row) + BOX.h / 2;
  const x2 = cellX(b.col);
  const y2 = cellY(b.row) + BOX.h / 2;
  const bend = Math.max(24, (x2 - x1) / 2);
  return `M${x1} ${y1}C${x1 + bend} ${y1} ${x2 - bend} ${y2} ${x2} ${y2}`;
}

/** The cell to move to from `id` with an arrow key: back along a link, on along one, or the next row in the column. */
export function neighbour(cells: readonly Cell[], edges: readonly GraphEdge[], id: string, key: 'ArrowLeft' | 'ArrowRight' | 'ArrowUp' | 'ArrowDown'): string | null {
  const at = cells.find((c) => c.id === id);
  if (!at) return null;
  if (key === 'ArrowLeft' || key === 'ArrowRight') {
    const ids = edges.filter((e) => (key === 'ArrowLeft' ? e.to === id : e.from === id)).map((e) => (key === 'ArrowLeft' ? e.from : e.to));
    const near = cells.filter((c) => ids.includes(c.id)).sort((a, b) => Math.abs(a.row - at.row) - Math.abs(b.row - at.row) || a.row - b.row);
    return near[0]?.id ?? null;
  }
  const same = cells.filter((c) => c.col === at.col).sort((a, b) => a.row - b.row);
  const i = same.findIndex((c) => c.id === id);
  return same[i + (key === 'ArrowDown' ? 1 : -1)]?.id ?? null;
}

/** The nodes in the order Tab visits them: left to right, top to bottom. */
export const tabOrder = (cells: readonly Cell[]): Cell[] => [...cells].sort((a, b) => a.col - b.col || a.row - b.row);

// The graph tab in the address: `tab=graph`, `gview=list`, `status=blocked`, `blocked=1`, `critical=1`, `node=<id>`.
const KEYS = ['tab', 'gview', 'status', 'blocked', 'critical', 'node'] as const;

export function decodeGraph(search: string): GraphView {
  const q = new URLSearchParams(search);
  const status = q.get('status');
  return {
    tab: q.get('tab') === 'graph' ? 'graph' : q.get('tab') === 'artifacts' ? 'artifacts' : 'overview',
    mode: q.get('gview') === 'list' ? 'list' : 'graph',
    ...(isStatus(status) ? { status } : {}),
    ...(q.get('blocked') === '1' ? { blocked: true } : {}),
    ...(q.get('critical') === '1' ? { critical: true } : {}),
    ...(q.get('node') ? { node: q.get('node')! } : {}),
  };
}

/** Writes the graph tab into `search`, keeping every other parameter. Only the open graph tab of a feature names itself. */
export function encodeGraph(search: string, v: GraphView, feature: string | null): string {
  const q = new URLSearchParams(search);
  for (const k of KEYS) q.delete(k);
  if (feature && v.tab === 'artifacts') q.set('tab', 'artifacts');
  if (feature && v.tab === 'graph') {
    q.set('tab', 'graph');
    if (v.mode === 'list') q.set('gview', 'list');
    if (v.status) q.set('status', v.status);
    if (v.blocked) q.set('blocked', '1');
    if (v.critical) q.set('critical', '1');
    if (v.node) q.set('node', v.node);
  }
  return q.toString();
}
