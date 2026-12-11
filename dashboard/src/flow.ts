// Flow docs as the page reads them (docs/design/spec-editor.md#flowcharts): the steps a `%% kbl A -> path#section`
// line binds, the status of each from the items that change its doc, and the diagram's nodes, edges and notes in list
// form. No DOM. The bindings, the reading of the diagram and every status come from kbl-core through the wasm build
// (`flow_read`, `Folder.flow_preview`, the feature page's `flows`); nothing here recomputes them. The drawn diagram is
// not built: it waits on the decision to add the Mermaid library.
import { plainDeep } from './plain-text.ts';
import { specHref } from './features.ts';
import { statusOf, STATUS_WORDS, type GraphStatus } from './feature-graph.ts';

/** The core's `StepStatus`. */
export type StepStatus = 'no_items' | 'not_started' | 'in_progress' | 'blocked' | 'done';

export interface StepItem {
  item: string;
  title: string;
  stage: string | null;
  stale: boolean;
  needs?: string | null;
  section?: string | null;
}

/** A bound step: the node, the file and section it names, the linked doc that file is, and its items. */
export interface FlowStep {
  id: string;
  doc: string;
  section?: string | null;
  a: number | null;
  items: StepItem[];
  status: StepStatus;
}

/** A linked flow doc and its bound steps as ingest last read them (the core's `FlowOverlay`). */
export interface FlowOverlay {
  a: number;
  repo: string;
  path: string;
  title: string;
  commit: string | null;
  error?: string | null;
  steps: FlowStep[];
}

export type DiagramKind = 'flowchart' | 'sequence' | 'other' | 'empty';
export type Unsupported = 'click' | 'init' | 'config' | 'html' | 'link' | 'diagram_type';

export interface Diagram {
  kind: DiagramKind;
  keyword?: string;
  direction?: string | null;
  nodes: { id: string; label: string; line: number }[];
  edges: { from: string; to: string; label?: string; line: number }[];
  notes: { over: string[]; text: string; line: number }[];
  unsupported: { feature: Unsupported; line: number }[];
  unread: number[];
  too_large: boolean;
}

/** The core's `flow::read`: the diagram in list form, the bindings and the problems with them. */
export interface FlowRead {
  diagram: Diagram;
  bindings: { id: string; doc: string; section?: string | null }[];
  problems: { line: number; message: string }[];
}

/** What the editor's preview reads: the text's read, and its steps against the page's fold, or null before it loads. */
export interface FlowPreview {
  read: FlowRead;
  steps: FlowStep[] | null;
}

/** The words and the mark for a step's status. Status is never shown by colour alone. */
export const STEP_WORDS: Record<StepStatus, { label: string; glyph: string }> = {
  no_items: { label: 'No items', glyph: '○' },
  not_started: { label: 'Not started', glyph: '·' },
  in_progress: { label: 'In progress', glyph: '◐' },
  blocked: { label: 'Blocked', glyph: '■' },
  done: { label: 'Done', glyph: '✓' },
};

const STEP_STATUSES = Object.keys(STEP_WORDS) as StepStatus[];
export const isStepStatus = (s: unknown): s is StepStatus => typeof s === 'string' && (STEP_STATUSES as string[]).includes(s);

/** What each feature KBL does not draw is called, for the line that sends the reader to GitHub. */
export const UNSUPPORTED_WORDS: Record<Unsupported, string> = {
  click: 'a click handler',
  init: 'an init directive',
  config: 'front-matter configuration',
  html: 'HTML in a label',
  link: 'participant links or properties',
  diagram_type: 'a diagram type other than a flowchart or a sequence diagram',
};

/** The line the view shows when the diagram uses something the list form does not read. */
export const UNSUPPORTED_LINE = 'This diagram uses features KBL does not draw. Open on GitHub.';
/** The line every flow view shows until the drawn diagram is built. */
export const NOT_DRAWN_LINE = 'The drawn diagram is not built yet: KBL shows the steps as a list until the Mermaid library is added.';

/** An item's status as the graph shows it: the same words and marks. */
export function itemStatus(i: Pick<StepItem, 'stage' | 'stale' | 'needs'>): { status: GraphStatus; label: string; glyph: string } {
  const status = statusOf({ stage: i.stage, stale: i.stale, needs: i.needs ?? null });
  return { status, ...STATUS_WORDS[status] };
}

/** A step's status in words, with its mark. An unknown status from a newer build reads as no items. */
export function stepStatus(s: Pick<FlowStep, 'status'>): { status: StepStatus; label: string; glyph: string } {
  const status = isStepStatus(s.status) ? s.status : 'no_items';
  return { status, ...STEP_WORDS[status] };
}

/** `docs/api.yaml#GET /a`, or the path alone. */
export const bindingText = (b: { doc: string; section?: string | null }): string => (b.section ? `${b.doc}#${b.section}` : b.doc);

/** How a step's items read in one line: "2 items: 1 done, 1 held". */
export function itemsText(items: readonly StepItem[]): string {
  if (!items.length) return 'No item changes this file.';
  const counts = new Map<string, number>();
  for (const i of items) {
    const l = itemStatus(i).label.toLowerCase();
    counts.set(l, (counts.get(l) ?? 0) + 1);
  }
  const parts = [...counts].map(([l, n]) => `${n} ${l}`);
  return `${items.length} ${items.length === 1 ? 'item' : 'items'}: ${parts.join(', ')}.`;
}

/** The kinds of unsupported feature a diagram uses, each once, in the order first met. */
export function unsupportedKinds(d: Pick<Diagram, 'unsupported'>): Unsupported[] {
  return [...new Set(d.unsupported.map((u) => u.feature))].filter((f) => f in UNSUPPORTED_WORDS);
}

/** Whether the list form shows the whole diagram: a flowchart or sequence diagram, read whole, with nothing unsupported. */
export const readWhole = (d: Diagram): boolean => (d.kind === 'flowchart' || d.kind === 'sequence') && !d.too_large && !d.unsupported.length && !d.unread.length;

/** What the list form says about the diagram before listing it. */
export function diagramNote(d: Diagram): string {
  if (d.too_large) return 'The file is over 256 KiB, the most the list form reads.';
  if (d.kind === 'empty') return 'The text has no diagram yet.';
  if (d.kind === 'other') return 'KBL reads flowcharts and sequence diagrams only.';
  const what = d.kind === 'flowchart' ? `A flowchart${d.direction ? `, ${d.direction}` : ''}` : 'A sequence diagram';
  const n = d.kind === 'flowchart' ? `${d.nodes.length} ${d.nodes.length === 1 ? 'node' : 'nodes'}` : `${d.nodes.length} ${d.nodes.length === 1 ? 'participant' : 'participants'}`;
  const e = d.kind === 'flowchart' ? `${d.edges.length} ${d.edges.length === 1 ? 'edge' : 'edges'}` : `${d.edges.length} ${d.edges.length === 1 ? 'message' : 'messages'}`;
  const unread = d.unread.length ? ` ${d.unread.length} ${d.unread.length === 1 ? 'line was' : 'lines were'} not read: line ${d.unread.slice(0, 5).join(', ')}${d.unread.length > 5 ? ' and more' : ''}.` : '';
  return `${what}: ${n}, ${e}.${unread}`;
}

/** The label of a node by id, for an edge's ends; the id itself when the diagram gives none. */
export function labelOf(d: Pick<Diagram, 'nodes'>, id: string): string {
  const n = d.nodes.find((x) => x.id === id);
  return n && n.label && n.label !== id ? `${n.label} (${id})` : id;
}

/** The flow doc on GitHub, at the commit ingest read, when the feature's source is GitHub. */
export const flowHref = (source: string | null, f: Pick<FlowOverlay, 'repo' | 'path' | 'commit'>): string | null => specHref(source, f, f.commit);

/** Parses `flow_read` or a step list's JSON with every string made plain. Null for what this build does not read. */
export function parseFlowRead(json: string): FlowRead | null {
  try {
    const r: unknown = JSON.parse(json);
    if (!r || typeof r !== 'object' || !('diagram' in r) || !('bindings' in r)) return null;
    return plainDeep(r as FlowRead);
  } catch {
    return null;
  }
}

/** Parses `Folder.flow_preview`'s answer; null for `null` or what this build does not read. */
export function parseFlowPreview(json: string | null): FlowPreview | null {
  if (!json) return null;
  try {
    const r: unknown = JSON.parse(json);
    if (!r || typeof r !== 'object' || !('read' in r) || !Array.isArray((r as FlowPreview).steps)) return null;
    return plainDeep(r as FlowPreview);
  } catch {
    return null;
  }
}

/** The page's flow overlays, with every string made plain. A page from an older build has none. */
export const flowsOf = (page: { flows?: FlowOverlay[] } | null | undefined): FlowOverlay[] => (Array.isArray(page?.flows) ? plainDeep(page.flows) : []);
