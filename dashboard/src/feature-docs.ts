// A feature's artifacts on the page (docs/design/spec-editor.md#routes): the tracker's docs read, what each button
// may do, and the request each one sends. No DOM. The log holds links and bounded summaries, never a file's text,
// so everything here is a path, a number, a role or a count. "Artifact" is the page's word for a doc.
import { plainDeep } from './plain-text.ts';
import type { Control } from './features.ts';
import type { Request } from './writes.ts';

export type DocKind = 'spec' | 'design' | 'component' | 'api' | 'model' | 'flow';
export type RelKind = 'uses' | 'accepts' | 'returns' | 'references' | 'covers';
export type DocRole = 'changes' | 'reads';

/** The caps the fold enforces (core/src/work.rs), so a form refuses what the tracker would. */
export const DOC_LIMITS = { repo: 256, path: 256, title: 120, section: 128, why: 200, docs: 60, rels: 300 } as const;

export const KIND_ORDER: readonly DocKind[] = ['spec', 'design', 'component', 'api', 'model', 'flow'];
export const KIND_LABEL: Record<DocKind, string> = {
  spec: 'Spec',
  design: 'Design',
  component: 'Component',
  api: 'API (OpenAPI)',
  model: 'Data model (JSON Schema)',
  flow: 'Flowchart (Mermaid)',
};
export const REL_LABEL: Record<RelKind, string> = {
  uses: 'uses',
  accepts: 'accepts',
  returns: 'returns',
  references: 'references',
  covers: 'covers',
};
export const ROLE_LABEL: Record<DocRole, string> = { changes: 'changes', reads: 'reads' };

export interface DocRow {
  a: number;
  kind: DocKind;
  repo: string;
  path: string;
  title: string;
  by: string;
  read: { commit: string; digest: string; bytes: number; found: { ops: number; defs: number; refs: number; sections: number; covers: number[] } } | null;
  error: { code: string; at: number } | null;
  failing: boolean;
}
export interface RelRow { l: number; from: number; to: number; rel: RelKind; by: string }
export interface DerivedRelRow { from: number; to: number; rel: RelKind }
export interface ItemLinkRow { item: string; title: string | null; a: number; role: DocRole; section: string | null; by: string }
export interface EdgeRow { kind: 'hard' | 'derived'; item: string; on: string; by?: string | null; why?: string | null; reason?: string | null }
export interface NotAppliedRow { item: string; on: string; cycle: boolean; reason: string }

export interface DocsPage {
  feature: string;
  closed: boolean;
  docs: DocRow[];
  rels: RelRow[];
  derivedRels: DerivedRelRow[];
  unlinkedRefs: { doc: number; path: string }[];
  itemLinks: ItemLinkRow[];
  items: { id: string; title: string }[];
  edges: EdgeRow[];
  notApplied: NotAppliedRow[];
  dismissed: { item: string; on: string }[];
  overlaps: { doc: number; a: string; b: string }[];
  /** What the signed-in person may do, as the tracker's own checks say. The routes decide again. */
  viewer: { role: string; link: boolean; wire: boolean };
}

const isKind = (k: unknown): k is DocKind => typeof k === 'string' && (KIND_ORDER as readonly string[]).includes(k);
const list = (x: unknown): unknown[] => (Array.isArray(x) ? x : []);

/** Reads the tracker's docs answer, or null for one this build does not read. */
export function parseDocs(body: unknown): DocsPage | null {
  const b = body as Record<string, unknown> | null;
  if (!b || typeof b.feature !== 'string' || !Array.isArray(b.docs) || !b.viewer || typeof b.viewer !== 'object') return null;
  const v = b.viewer as Record<string, unknown>;
  const docs = (b.docs as Record<string, unknown>[]).filter((d) => typeof d?.a === 'number' && isKind(d.kind) && typeof d.path === 'string' && typeof d.repo === 'string');
  return plainDeep({
    feature: b.feature,
    closed: b.closed === true,
    docs: docs.map((d) => ({ ...d, title: typeof d.title === 'string' ? d.title : String(d.path), by: String(d.by ?? ''), read: d.read ?? null, error: d.error ?? null, failing: d.failing === true })) as unknown as DocRow[],
    rels: list(b.rels) as RelRow[],
    derivedRels: list(b.derived_rels) as DerivedRelRow[],
    unlinkedRefs: list(b.unlinked_refs) as { doc: number; path: string }[],
    itemLinks: list(b.item_links) as ItemLinkRow[],
    items: list(b.items) as { id: string; title: string }[],
    edges: list(b.edges) as EdgeRow[],
    notApplied: list(b.not_applied) as NotAppliedRow[],
    dismissed: list(b.dismissed) as { item: string; on: string }[],
    overlaps: list(b.overlaps) as { doc: number; a: string; b: string }[],
    viewer: { role: String(v.role ?? ''), link: v.link === true, wire: v.wire === true },
  });
}

export const docsGet = (feature: string): Request => ({ path: '/v1/work/features/docs/get', body: { feature } });

const DOCS = '/v1/work/features/docs';
const EDGES = '/v1/work/features/edges';

export function linkRequest(feature: string, a: { kind: DocKind; repo: string; path: string; title: string }): Request {
  return { path: `${DOCS}/link`, body: { feature, doc_kind: a.kind, repo: a.repo.trim(), path: a.path.trim(), title: a.title.trim() } };
}
export const unlinkRequest = (feature: string, doc: number): Request => ({ path: `${DOCS}/unlink`, body: { feature, doc } });
export const relRequest = (feature: string, a: { from: number; to: number; rel: RelKind }): Request => ({ path: `${DOCS}/rel`, body: { feature, from: a.from, to: a.to, rel: a.rel } });
export const relRemoveRequest = (feature: string, rel: number): Request => ({ path: `${DOCS}/rel/remove`, body: { feature, rel } });
export function itemDocRequest(feature: string, a: { item: string; doc: number; role: DocRole; section?: string }): Request {
  const body: Record<string, unknown> = { feature, item: a.item, doc: a.doc, role: a.role };
  if (a.section?.trim()) body.section = a.section.trim();
  return { path: `${DOCS}/items`, body };
}
export const itemDocRemoveRequest = (feature: string, item: string, doc: number): Request => ({ path: `${DOCS}/items/remove`, body: { feature, item, doc } });
export const edgeRequest = (feature: string, how: 'add' | 'remove' | 'dismiss' | 'restore', item: string, on: string, why = ''): Request => ({
  path: `${EDGES}/${how}`,
  body: how === 'add' && why.trim() ? { feature, item, on, why: why.trim() } : { feature, item, on },
});

/** Why a path is not one the tracker takes, in words, or '' when it is. The same rule the fold applies. */
export function pathProblem(path: string): string {
  const p = path.trim();
  if (!p) return 'Give the file path inside the repo, such as docs/design/retention.md.';
  if (p.length > DOC_LIMITS.path) return `A path holds at most ${DOC_LIMITS.path} bytes.`;
  if ([...p].some((c) => c.charCodeAt(0) < 32 || c === '\u007f' || c === '\\')) return 'A path has no backslash or control character.';
  if (p.split('/').some((s) => s === '' || s === '.' || s === '..')) return 'A path is plain folders and a file name: no .., no leading slash, no empty folder.';
  return '';
}

export const repoProblem = (repo: string): string => {
  const r = repo.trim();
  if (!r) return 'Give the repo as owner/name.';
  if (new TextEncoder().encode(r).length > DOC_LIMITS.repo) return `A repo holds at most ${DOC_LIMITS.repo} bytes.`;
  if (/\s|[\u0000-\u001f\u007f]/.test(r)) return 'A repo has no spaces.';
  return '';
};

export const titleProblem = (title: string): string => {
  const t = title.trim();
  if (!t) return 'Give the artifact a title.';
  if (new TextEncoder().encode(t).length > DOC_LIMITS.title) return `A title holds at most ${DOC_LIMITS.title} bytes.`;
  return /[\u0000-\u001f\u007f]/.test(t) ? 'A title is one line.' : '';
};

/** The kind a file path suggests, so the form starts on a sensible choice. */
export function kindFor(path: string): DocKind {
  const p = path.trim().toLowerCase();
  if (/\.(mmd|mermaid)$/.test(p)) return 'flow';
  if (/schema.*\.(json|ya?ml)$|\.schema\.json$|(^|\/)models?\//.test(p)) return 'model';
  if (/openapi|swagger|(^|\/)api\/.*\.(json|ya?ml)$/.test(p)) return 'api';
  return 'spec';
}

export const REASONS = {
  signedOut: 'Sign in to act.',
  checking: 'Checking what you may do.',
  closed: 'This feature is closed.',
  link: 'Only the owner or a decider can link or unlink a file.',
  wire: 'Only a triager or above can wire work to files and to each other.',
  noViewer: 'The tracker did not say what you may do. Reload the page.',
} as const;

export interface DocsContext {
  signedIn: boolean;
  checking: boolean;
  page: DocsPage | null;
}

/** Whether each kind of change is open to this person, with the sentence that says why not. */
export function docControls(c: DocsContext): { link: Control; wire: Control } {
  const no = (reason: string): { link: Control; wire: Control } => ({ link: { enabled: false, reason }, wire: { enabled: false, reason } });
  if (!c.signedIn) return no(REASONS.signedOut);
  if (!c.page) return no(c.checking ? REASONS.checking : REASONS.noViewer);
  if (c.page.closed) return no(REASONS.closed);
  const v = c.page.viewer;
  return {
    link: v.link ? { enabled: true, reason: '' } : { enabled: false, reason: REASONS.link },
    wire: v.wire ? { enabled: true, reason: '' } : { enabled: false, reason: REASONS.wire },
  };
}

const SHORT = (c: string) => c.slice(0, 7);

/** Words for a failed read, by the code ingest wrote. */
export const READ_ERROR: Record<string, string> = {
  too_large: 'the file is over 256 KiB',
  not_text: 'the file is not text',
  bad_syntax: 'the file does not parse',
  too_deep: 'the file nests too deep',
  unsupported_version: 'the file is not an OpenAPI 3 or JSON Schema 2020-12 file',
  not_found: 'the file was not found on the default branch',
};

/** What the page says of a doc's state: never read, read at a commit, or read and since failing. */
export function docState(d: DocRow): string {
  const err = d.failing && d.error ? `Last read failed: ${READ_ERROR[d.error.code] ?? d.error.code}.` : '';
  if (d.read) {
    const f = d.read.found;
    const found = [f.ops && `${f.ops} ${f.ops === 1 ? 'operation' : 'operations'}`, f.defs && `${f.defs} ${f.defs === 1 ? 'definition' : 'definitions'}`, f.sections && `${f.sections} ${f.sections === 1 ? 'section' : 'sections'}`, f.covers.length && `covers ${f.covers.map((n) => `D${n}`).join(', ')}`].filter(Boolean).join(', ');
    return [`Read at ${SHORT(d.read.commit)} on the default branch${found ? `: ${found}` : ''}.`, err].filter(Boolean).join(' ');
  }
  return err || 'Not read yet. Ingest reads it from the default branch.';
}

/** Docs grouped by kind, in the order a person reads them. */
export function groupDocs(docs: readonly DocRow[]): { kind: DocKind; docs: DocRow[] }[] {
  return KIND_ORDER.map((kind) => ({ kind, docs: docs.filter((d) => d.kind === kind).sort((a, b) => a.path.localeCompare(b.path)) })).filter((g) => g.docs.length);
}

/** The docs by number, for the sentences that name one. */
export const docName = (page: DocsPage, a: number): string => page.docs.find((d) => d.a === a)?.path ?? `artifact ${a}`;

/** One line for a rel: "api/orders.yaml returns models/order.json". */
export const relText = (page: DocsPage, r: { from: number; to: number; rel: RelKind }): string => `${docName(page, r.from)} ${REL_LABEL[r.rel]} ${docName(page, r.to)}`;

/** The docs an item links, newest link last, for the item's row. */
export function linksOf(page: DocsPage, item: string): ItemLinkRow[] {
  return page.itemLinks.filter((l) => l.item === item);
}
