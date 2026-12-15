// A feature's artifacts on the page (docs/design/spec-editor.md#routes): the tracker's docs read, what each button
// may do, and the request each one sends. No DOM. The log holds links and bounded summaries, never a file's text,
// so everything here is a path, a number, a role or a count. "Artifact" is the page's word for a doc.
import { plainDeep } from './plain-text.ts';
import type { Control } from './features.ts';
import type { Request } from './writes.ts';
import { parseCode, type CodePage } from './code.ts';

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
  read: { commit: string; digest: string; bytes: number; found: { ops: number; defs: number; refs: number; sections: number; covers: number[]; nodes?: number } } | null;
  error: { code: string; at: number } | null;
  failing: boolean;
  /** The newest save as a pull request and how it ended, or null when none was asked for. */
  save: DocSave | null;
  /** The pull request the doc was last saved to, with its head after that save. */
  pr: DocPr | null;
}
export type SaveCode = 'conflict' | 'no_access' | 'no_grant' | 'expired' | 'refused';
export interface DocSave {
  request: number;
  by: string;
  mode: 'new_pr' | 'update_pr';
  base: string;
  state: 'pending' | 'saved' | 'failed';
  pr?: string | null;
  head?: string | null;
  code?: SaveCode | null;
  why?: string | null;
}
export interface DocPr { request: number; by: string; pr: string; head: string }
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
  /** What analysis agents proposed, with why an accept would be refused now. */
  proposals: LinkRow[];
  /** The open analysis item under the feature, or null when no agent is asked to map the docs. */
  analysis: string | null;
  /** The feature's code links, each repo's call graph in force and the code overlaps. */
  code: CodePage;
  /** What the signed-in person may do, as the tracker's own checks say. The routes decide again. */
  viewer: { role: string; link: boolean; wire: boolean; save: boolean; saveOff: string; decideLinks: boolean; analysis: boolean; codeLink: boolean; codeSearch: boolean };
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
    docs: docs.map((d) => ({ ...d, title: typeof d.title === 'string' ? d.title : String(d.path), by: String(d.by ?? ''), read: d.read ?? null, error: d.error ?? null, failing: d.failing === true, save: saveOf(d.save), pr: prOf(d.pr) })) as unknown as DocRow[],
    rels: list(b.rels) as RelRow[],
    derivedRels: list(b.derived_rels) as DerivedRelRow[],
    unlinkedRefs: list(b.unlinked_refs) as { doc: number; path: string }[],
    itemLinks: list(b.item_links) as ItemLinkRow[],
    items: list(b.items) as { id: string; title: string }[],
    edges: list(b.edges) as EdgeRow[],
    notApplied: list(b.not_applied) as NotAppliedRow[],
    dismissed: list(b.dismissed) as { item: string; on: string }[],
    overlaps: list(b.overlaps) as { doc: number; a: string; b: string }[],
    proposals: parseLinks(b.proposals),
    analysis: typeof b.analysis === 'string' ? b.analysis : null,
    code: parseCode(b.code),
    viewer: { role: String(v.role ?? ''), link: v.link === true, wire: v.wire === true, save: v.save === true, saveOff: typeof v.save_off === 'string' ? v.save_off : '', decideLinks: v.decide_links === true, analysis: v.analysis === true, codeLink: v.code_link === true, codeSearch: v.code_search === true },
  });
}

const COMMIT = /^[0-9a-f]{40}$/;
/** Only an https address is a link the page draws. */
const httpsUrl = (u: unknown): string | null => (typeof u === 'string' && /^https:\/\/[^\s]+$/.test(u) ? u : null);

function saveOf(x: unknown): DocSave | null {
  const v = x as Record<string, unknown> | null | undefined;
  if (!v || typeof v.request !== 'number' || typeof v.by !== 'string' || !['pending', 'saved', 'failed'].includes(String(v.state))) return null;
  return {
    request: v.request,
    by: v.by,
    mode: v.mode === 'update_pr' ? 'update_pr' : 'new_pr',
    base: String(v.base ?? ''),
    state: v.state as DocSave['state'],
    pr: httpsUrl(v.pr),
    head: typeof v.head === 'string' ? v.head : null,
    code: typeof v.code === 'string' ? (v.code as SaveCode) : null,
    why: typeof v.why === 'string' ? v.why : null,
  };
}

function prOf(x: unknown): DocPr | null {
  const v = x as Record<string, unknown> | null | undefined;
  const pr = httpsUrl(v?.pr);
  if (!v || !pr || typeof v.request !== 'number' || typeof v.by !== 'string' || typeof v.head !== 'string' || !COMMIT.test(v.head)) return null;
  return { request: v.request, by: v.by, pr, head: v.head };
}

/**
 * Where a save of `d` by `person` goes. An update of the person's own pull request at its head, unless the last
 * save ran into a conflict after it; otherwise a new pull request based on the commit ingest last read. Null when
 * there is neither: nothing to base a pull request on.
 */
export function savePlan(d: DocRow, person: string): { mode: 'new_pr' | 'update_pr'; base: string } | null {
  const conflicted = d.save?.state === 'failed' && d.save.code === 'conflict' && (!d.pr || d.save.request > d.pr.request);
  if (d.pr && d.pr.by === person && !conflicted) return { mode: 'update_pr', base: d.pr.head };
  return d.read && COMMIT.test(d.read.commit) ? { mode: 'new_pr', base: d.read.commit } : null;
}

/** The save request: the text goes to the tracker, which keeps it in memory until GitHub sends the browser back. */
export function saveRequest(feature: string, d: DocRow, person: string, text: string, back: string): Request | null {
  const plan = savePlan(d, person);
  return plan ? { path: `${DOCS}/save`, body: { feature, doc: d.a, base: plan.base, text, mode: plan.mode, return: back } } : null;
}

/** Words for a save that failed, by the code the tracker wrote. A conflict keeps the draft. */
export const SAVE_ERROR: Record<SaveCode, string> = {
  conflict: 'The file or its pull request moved on GitHub since you opened it, so nothing was saved. Your draft stays in this browser: bring your changes over to the newer version on GitHub, or save again once the branch is merged or deleted.',
  no_access: 'GitHub says your account or the KBL App cannot see this repo, so nothing was saved. Your draft stays in this browser.',
  no_grant: 'GitHub says your account or the KBL App may not write to this repo, so nothing was saved. Your draft stays in this browser.',
  expired: 'The save took too long or the tracker restarted, so nothing was saved. Your draft stays in this browser. Save again.',
  refused: 'GitHub did not take the save, so nothing was saved. Your draft stays in this browser. Save again, and ask an admin if it keeps failing.',
};

/** Why Save is off, by the tracker's `save_off`. */
export const SAVE_OFF: Record<string, string> = {
  not_configured: 'Saving as a pull request is not set up on this tracker. Your draft stays in this browser.',
  not_github: 'Only an artifact of a feature in a GitHub repo can be saved as a pull request. Your draft stays in this browser.',
  triager_required: 'Only a triager or above can save as a pull request.',
  feature_closed: 'This feature is closed.',
};

/** One line on the doc's last save: under way, the pull request it made, or why it failed. */
export function saveState(d: DocRow): string {
  const s = d.save;
  if (!s) return '';
  if (s.state === 'pending') return `${s.by} is saving this as a pull request.`;
  if (s.state === 'saved') return `Saved by ${s.by} as a pull request.`;
  return `The last save, by ${s.by}, failed: ${SAVE_ERROR[s.code ?? 'refused'] ?? SAVE_ERROR.refused}`;
}

/** The save's result the tracker puts on the address when GitHub sends the browser back. Read once and dropped. */
export function takeSaveResult(search: string): { message: string | null; failed: boolean; search: string } {
  const q = new URLSearchParams(search);
  const saved = q.get('saved');
  const code = q.get('save_error');
  if (saved === null && code === null) return { message: null, failed: false, search };
  q.delete('saved');
  q.delete('save_error');
  const rest = q.size ? `?${q}` : '';
  if (code !== null) return { message: SAVE_ERROR[code as SaveCode] ?? SAVE_ERROR.refused, failed: true, search: rest };
  return { message: 'Saved as a pull request. The artifact shows its link; ingest reads the file again once it merges.', failed: false, search: rest };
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
  decideLinks: 'Only a triager or above can accept or reject a proposed link.',
  decided: 'Someone already decided this proposal.',
  analysis: 'Only a triager, the owner or a decider can ask an agent to map the artifacts.',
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
    const found = [f.ops && `${f.ops} ${f.ops === 1 ? 'operation' : 'operations'}`, f.defs && `${f.defs} ${f.defs === 1 ? 'definition' : 'definitions'}`, f.sections && `${f.sections} ${f.sections === 1 ? 'section' : 'sections'}`, f.nodes && `${f.nodes} bound ${f.nodes === 1 ? 'step' : 'steps'}`, f.covers.length && `covers ${f.covers.map((n) => `D${n}`).join(', ')}`].filter(Boolean).join(', ');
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

/** What an analysis agent proposed (core/src/work.rs `LinkProposal`). It binds nothing until a person accepts it. */
export type LinkProposal =
  | { what: 'edge'; item: string; on: string }
  | { what: 'item_doc'; item: string; a: number; role: DocRole; section?: string | null }
  | { what: 'doc'; doc_kind: DocKind; repo: string; path: string; title: string }
  | { what: 'doc_rel'; from: number; to: number; rel: RelKind }
  | { what: 'item_code'; item: string; repo: string; symbol: string };
export type LinkState =
  | { state: 'open' }
  | { state: 'accepted'; by: string; at: number }
  | { state: 'rejected'; by: string; at: number }
  | { state: 'confirmed'; at: number };
/** One proposal in the queue, as the core's `link_queue` gives it to the tracker and to the page's fold alike. */
export interface LinkRow {
  q: number;
  link: LinkProposal;
  reason: string;
  docs: number[];
  /** The agent, and the analysis item and attempt it held. */
  by: string;
  item: string;
  attempt: number;
  state: LinkState;
  /** For an open one, why an accept would be refused now, by the fold's own check; absent when it would be taken. */
  refused?: string;
}

const LINK_WHATS = ['edge', 'item_doc', 'doc', 'doc_rel', 'item_code'];
const LINK_STATES = ['open', 'accepted', 'rejected', 'confirmed'];

/** The queue's rows this build reads: a numbered proposal of a known kind in a known state. Others are left out. */
export function parseLinks(x: unknown): LinkRow[] {
  return list(x).filter((r): r is LinkRow => {
    const v = r as Record<string, unknown> | null;
    const link = v?.link as Record<string, unknown> | undefined;
    const state = v?.state as Record<string, unknown> | undefined;
    return !!v && typeof v.q === 'number' && typeof v.reason === 'string' && typeof v.by === 'string' && LINK_WHATS.includes(String(link?.what)) && LINK_STATES.includes(String(state?.state));
  }).map((r) => ({ ...r, docs: Array.isArray(r.docs) ? r.docs : [] }));
}

export const linkAcceptRequest = (feature: string, proposal: number): Request => ({ path: '/v1/work/features/analysis/accept', body: { feature, proposal } });
export const analysisRequest = (feature: string): Request => ({ path: '/v1/work/features/analysis/request', body: { feature } });
export const linkRejectRequest = (feature: string, proposal: number, reason: string): Request => ({ path: '/v1/work/features/analysis/reject', body: { feature, proposal, reason: reason.trim() } });

/** The fold's cap on a reject's reason, in bytes. */
export const LINK_REJECT_MAX = 1024;
export const linkRejectProblem = (reason: string): string => {
  const r = reason.trim();
  if (!r) return 'Say why, so the agent and the next person know.';
  return new TextEncoder().encode(r).length > LINK_REJECT_MAX ? `A reason holds at most ${LINK_REJECT_MAX} bytes.` : '';
};

/** One sentence for what a proposal would add: "t1 waits for t2", "link docs/a.md (Spec) in o/r". */
export function linkText(page: Pick<DocsPage, 'docs'>, l: LinkProposal): string {
  const doc = (a: number) => page.docs.find((d) => d.a === a)?.path ?? `artifact ${a}`;
  switch (l.what) {
    case 'edge':
      return `${l.item} waits for ${l.on}`;
    case 'item_doc':
      return `${l.item} ${ROLE_LABEL[l.role] ?? l.role} ${doc(l.a)}${l.section ? ` in ${l.section}` : ''}`;
    case 'doc':
      return `link ${l.path} in ${l.repo} as ${KIND_LABEL[l.doc_kind] ?? l.doc_kind}, titled ${l.title}`;
    case 'doc_rel':
      return `${doc(l.from)} ${REL_LABEL[l.rel] ?? l.rel} ${doc(l.to)}`;
    case 'item_code':
      return `${l.item} changes ${l.symbol} in ${l.repo}`;
  }
}

/** Words for why an accept would be refused now, by the fold's code. */
export const LINK_REFUSED: Record<string, string> = {
  cycle: 'Accepting it would make two items wait for each other.',
  not_yet: 'This tracker cannot accept a link to code yet: it is older than the code index.',
  no_change: 'It is already there.',
  duplicate: 'It is already there.',
  unknown_doc: 'An artifact it names is no longer linked.',
  outside_feature: 'An item it names is no longer under this feature.',
  limit_reached: 'A limit on this feature is reached.',
  feature_item: 'It names the feature itself, not one of its items.',
  feature_closed: 'This feature is closed.',
  bad_path: 'Its path is not one the tracker takes.',
  too_long: 'One of its fields is too long.',
};
export const linkRefusedText = (code: string): string => LINK_REFUSED[code] ?? `The tracker would refuse it (${code}).`;

/** Where a proposal stands, in words; '' for an open one. */
export function linkStateText(s: LinkState): string {
  if (s.state === 'accepted') return `Accepted by ${s.by}.`;
  if (s.state === 'rejected') return `Rejected by ${s.by}.`;
  if (s.state === 'confirmed') return 'Confirmed: the artifacts already make this dependency.';
  return '';
}

/** The queue as the page shows it: open proposals first, oldest first, then the decided ones, newest first. */
export function linkQueue(page: Pick<DocsPage, 'proposals'>): LinkRow[] {
  const open = page.proposals.filter((p) => p.state.state === 'open').sort((a, b) => a.q - b.q);
  const done = page.proposals.filter((p) => p.state.state !== 'open').sort((a, b) => b.q - a.q);
  return [...open, ...done];
}

/** Whether Accept and Reject are open on proposal `p`, with the sentence that says why not. The route decides again. */
export function linkControls(c: DocsContext, p: LinkRow): { accept: Control; reject: Control } {
  const no = (reason: string) => ({ enabled: false, reason });
  if (!c.signedIn) return { accept: no(REASONS.signedOut), reject: no(REASONS.signedOut) };
  if (!c.page) return { accept: no(c.checking ? REASONS.checking : REASONS.noViewer), reject: no(c.checking ? REASONS.checking : REASONS.noViewer) };
  if (c.page.closed) return { accept: no(REASONS.closed), reject: no(REASONS.closed) };
  if (p.state.state !== 'open') return { accept: no(REASONS.decided), reject: no(REASONS.decided) };
  if (!c.page.viewer.decideLinks) return { accept: no(REASONS.decideLinks), reject: no(REASONS.decideLinks) };
  const yes = { enabled: true, reason: '' };
  return { accept: p.refused ? no(linkRefusedText(p.refused)) : yes, reject: yes };
}

/**
 * What the page's own fold says of the queue, for knowing when to read it again: the proposals' numbers and states.
 * An agent proposes while the tab is open, and the page's fold sees it first.
 */
export const linksStamp = (links: readonly { q: number; state: { state: string } }[] | undefined): string => (links ?? []).map((l) => `${l.q}:${l.state.state}`).join(',');

/** Whether a person may ask an agent to map the artifacts now: one analysis item at a time. */
export function analysisControl(c: DocsContext): Control {
  if (!c.signedIn) return { enabled: false, reason: REASONS.signedOut };
  if (!c.page) return { enabled: false, reason: c.checking ? REASONS.checking : REASONS.noViewer };
  if (c.page.closed) return { enabled: false, reason: REASONS.closed };
  if (!c.page.viewer.analysis) return { enabled: false, reason: REASONS.analysis };
  if (c.page.analysis) return { enabled: false, reason: `An agent is already asked to map the artifacts (${c.page.analysis}).` };
  return { enabled: true, reason: '' };
}
