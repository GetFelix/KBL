// Feature spaces on the page (docs/design/feature-spaces.md#the-dashboard): the list, one feature's page,
// what each button does and when it is enabled, and the request each button sends. No DOM.
// Everything shown is a field the log recorded. The light is the fold's own `feature_light`, read
// through the wasm build; nothing here recomputes it, ranks a person or calls a model.
import { outcome, type Outcome, type Request } from './writes.ts';
import { plain, plainDeep } from './plain-text.ts';
import type { FlowOverlay } from './flow.ts';

/** The caps the fold enforces (core/src/work.rs), so a form refuses what the tracker would. */
export const LIMITS = {
  title: 120,
  ruling: 2048,
  thread: 4096,
  reason: 1024,
  rulings: 40,
  entries: 500,
  proposals: 500,
  retries: 5,
} as const;

export type LightName = 'green' | 'amber' | 'red' | 'gray' | 'closed';

/** The fold's `FeatureLight`: the colour and every count behind it. */
export interface FeatureLight {
  light: LightName;
  open: boolean;
  spec_published: boolean;
  open_proposals: number[];
  reserved?: number | null;
  open_questions: number[];
  uncovered: number[];
  needs_you: string[];
  budget_spent: boolean;
  not_done: string[];
  stale?: string[];
  open_rework?: string[];
  items: number;
  work_items: number;
}

export interface FeatureRow {
  id: string;
  title: string | null;
  owner: string;
  source: string | null;
  repo: string | null;
  upstream: string | null;
  /** `copied` is about the newest published commit; `fetched_ms` is the latest copy of any. */
  spec: { repo: string; path: string; commit: string | null; published_ms?: number | null; copied?: boolean; fetched_ms?: number | null } | null;
  version: number;
  closed: boolean;
  rulings: number;
  light: FeatureLight;
  /** The people assigned unfinished work under the feature. Rows from an older build have none. */
  holders?: string[];
}

export interface Ruling {
  n: number;
  title: string;
  text: string;
  by: string;
  at: number;
  spec_commit?: string | null;
  supersedes?: number | null;
  superseded_by?: number | null;
  from_proposal?: number | null;
}

export type ProposalSource =
  | { kind: 'agent'; agent: string; item: string; attempt: number }
  | { kind: 'upstream'; source: string; repo: string; issue: string; comment: string; author: string; url: string; digest: string; marked_by?: string };

export interface Proposal {
  p: number;
  title: string;
  text: string;
  by: string;
  at: number;
  source?: ProposalSource | null;
  /** The heading slug of the spec section it is about, which places it in the editor's margin. */
  section?: string | null;
  state: 'open' | 'rejected' | { accepted: { ruling: number } };
  decided_at?: number | null;
  source_change?: { state: 'edited' | 'removed'; digest?: string } | null;
}

export interface ThreadEntry {
  n: number;
  kind: 'comment' | 'question' | 'finding';
  by: string;
  at: number;
  reply_to?: number | null;
  source?: ProposalSource | null;
  resolved?: number | null;
  text: string | null;
}

export interface SpecCommit {
  commit: string;
  covers?: number[];
  by: string;
  at: number;
  digest?: string | null;
  fetched_ms?: number | null;
}

export type WriteBackState = { state: 'queued' } | { state: 'posted'; url: string; at: number } | { state: 'failed'; why: string; at: number };

export interface WriteBack {
  ruling: number;
  state: WriteBackState;
  retries?: number;
}

export interface FeatureItem {
  id: string;
  title: string;
  work: string;
  stage: string | null;
  holder: string | null;
  needs: string | null;
  stale: { rework: string; at: number; ruling?: number | null; replaced?: number | null } | null;
  rework_of: string | null;
  built_on: number | null;
}

/** One feature as the log holds it (`Folder.feature_json`). */
export interface FeaturePage {
  id: string;
  title: string | null;
  owner: string;
  source: string | null;
  repo: string | null;
  upstream: string | null;
  spec: { repo: string; path: string; at: number } | null;
  /** The newest good read of the spec file by ingest: its commit, the decisions its `kbl` markers name, the
   *  proofs they name and the sections with a requirement and no proof, and whether the read was made after
   *  the format 43 raise, so the readiness gate goes by it. */
  spec_read?: {
    commit: string;
    covers: number[];
    proofs?: { section: string; kind: 'check' | 'scenario'; name: string }[];
    unproven?: string[];
    gated?: boolean;
  } | null;
  published: SpecCommit[];
  thread: ThreadEntry[];
  rulings: Ruling[];
  current: number[];
  proposals: Proposal[];
  writebacks: WriteBack[];
  reserved: number | null;
  version: number;
  closed: { by: string; at: number } | null;
  light: FeatureLight;
  items: FeatureItem[];
  /** Analysis agents' link proposals, as the core's `link_queue` gives them (format 31). The Artifacts tab reads them from the tracker; the page's fold says when to read again. */
  links?: { q: number; state: { state: string } }[];
  /** The open analysis item under the feature, if any. */
  analysis?: string | null;
  /** The feature's flow docs and their bound steps, each at the status of the items that change its doc (`State::flow_overlays`). */
  flows?: FlowOverlay[];
}

/** What the tracker says the caller may do on the page, from the checks its routes run. */
export interface Viewer {
  person: string;
  role: string;
  owner: boolean;
  decide: boolean;
  comment: boolean;
  propose: boolean;
  close: boolean;
  retry: boolean;
}

/** A built item the commit panel offers to mark stale (`built` in the tracker's page read). */
export interface BuiltItem {
  id: string;
  title: string;
  work: string;
  stage: string | null;
  built_on: number | null;
}

/** What the tracker's page read adds to the log's: the viewer's permissions and the commit panel's list. */
export interface TrackerPage {
  viewer: Viewer;
  built: BuiltItem[];
  version: number;
}

const LIGHTS: Readonly<Record<LightName, string>> = { green: 'Green', amber: 'Amber', red: 'Red', gray: 'Gray', closed: 'Closed' };
const GLYPH: Readonly<Record<LightName, string>> = { green: '●', amber: '▲', red: '■', gray: '○', closed: '✕' };
const URGENCY: Readonly<Record<LightName, number>> = { red: 0, amber: 1, gray: 2, green: 3, closed: 4 };

/** The light's word. A colour is never the only signal. */
export const lightWord = (l: LightName): string => LIGHTS[l] ?? l;
/** A shape per light, so two lights differ without their colours. */
export const lightGlyph = (l: LightName): string => GLYPH[l] ?? '?';

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** Every recorded reason a red light is red, in the fold's check order. */
export function redReasons(f: FeatureLight): string[] {
  return [
    f.open_proposals.length ? plural(f.open_proposals.length, 'open proposal') : '',
    f.reserved ? 'an accepted proposal waits for its decision' : '',
    f.open_questions.length ? plural(f.open_questions.length, 'open question') : '',
    f.uncovered.length ? `${plural(f.uncovered.length, 'decision')} not in the spec` : '',
    f.stale?.length ? `${plural(f.stale.length, 'stale item')}` : '',
    f.open_rework?.length ? `${plural(f.open_rework.length, 'rework item')} open` : '',
    f.needs_you.length ? `${plural(f.needs_you.length, 'item')} waiting on a person` : '',
    f.budget_spent ? 'budget spent' : '',
  ].filter(Boolean);
}

/** The first reason the light is not green, in words, for a list row. The fold's check order, so the most urgent shows. */
export function lightReason(f: FeatureLight): string {
  switch (f.light) {
    case 'closed':
      return 'closed by a person';
    case 'gray':
      return 'no spec commit published';
    case 'green':
      return 'every condition holds';
    default:
  }
  if (f.light === 'red') return redReasons(f).join(', ');
  return f.work_items === 0 ? 'no work yet' : `${f.not_done.length} of ${f.items} items not done`;
}

/** Rows in the order a decider reads them: lights that need a person first, then by title. Not a ranking of anyone. */
export function sortRows(rows: readonly FeatureRow[]): FeatureRow[] {
  return [...rows].sort((a, b) => URGENCY[a.light.light] - URGENCY[b.light.light] || (a.title ?? a.id).localeCompare(b.title ?? b.id) || a.id.localeCompare(b.id));
}

/** One line of the page's checklist: a tick or a cross, what it counts, and the records it names. */
export interface Condition {
  key: string;
  ok: boolean;
  text: string;
  /** Items or numbers the count names, as links on the page. */
  refs: { kind: 'item' | 'proposal' | 'entry' | 'ruling'; id: string }[];
}

/** The design's conditions in its order, each with the count behind it, so a light is never unexplained. */
export function conditions(f: FeatureLight): Condition[] {
  const refs = (kind: 'item' | 'proposal' | 'entry' | 'ruling', ids: readonly (string | number)[]) => ids.map((id) => ({ kind, id: String(id) }));
  const done = f.items - f.not_done.length;
  return [
    { key: 'open', ok: f.open, text: f.open ? 'feature is open' : 'feature is closed', refs: [] },
    { key: 'spec', ok: f.spec_published, text: f.spec_published ? 'spec published' : 'no spec commit published', refs: [] },
    {
      key: 'proposals',
      ok: f.open_proposals.length === 0 && !f.reserved,
      text: f.open_proposals.length ? `no open proposals (${f.open_proposals.length})` : f.reserved ? 'an accepted proposal waits for its decision' : 'no open proposals',
      refs: refs('proposal', f.open_proposals),
    },
    { key: 'questions', ok: f.open_questions.length === 0, text: f.open_questions.length ? `no open questions (${f.open_questions.length})` : 'no open questions', refs: refs('entry', f.open_questions) },
    { key: 'covered', ok: f.uncovered.length === 0, text: f.uncovered.length ? `decisions in the spec (${plural(f.uncovered.length, 'decision')} missing)` : 'decisions in the spec', refs: refs('ruling', f.uncovered) },
    {
      key: 'stale',
      ok: !f.stale?.length && !f.open_rework?.length,
      text: f.stale?.length || f.open_rework?.length ? `nothing stale (${f.stale?.length ?? 0} stale, ${f.open_rework?.length ?? 0} rework open)` : 'nothing stale',
      refs: refs('item', [...(f.stale ?? []), ...(f.open_rework ?? [])]),
    },
    { key: 'needs', ok: f.needs_you.length === 0 && !f.budget_spent, text: f.budget_spent ? 'work budget spent' : f.needs_you.length ? `no item waits on a person (${f.needs_you.length})` : 'no item waits on a person', refs: refs('item', f.needs_you) },
    { key: 'work', ok: f.not_done.length === 0 && f.work_items > 0, text: f.work_items === 0 ? 'no work yet' : f.not_done.length ? `work done (${done} of ${f.items})` : `work done (${f.items} of ${f.items})`, refs: refs('item', f.not_done) },
  ];
}

/** `7c1e9a4` from a commit id. */
export const shortCommit = (c: string): string => c.slice(0, 7);

/** The commit on GitHub, when the feature's source is GitHub; no other host is guessed. */
export function specHref(source: string | null, spec: { repo: string; path: string }, commit: string | null): string | null {
  if (source !== 'github' || !/^[\w.-]+\/[\w.-]+$/.test(spec.repo)) return null;
  const path = spec.path.split('/').map(encodeURIComponent).join('/');
  return `https://github.com/${spec.repo}/blob/${commit ?? 'HEAD'}/${path}`;
}

/** The upstream comment's address, only when it is a plain https link. */
export function safeUrl(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === 'https:' ? u.href : null;
  } catch {
    return null;
  }
}

const encoder = new TextEncoder();
/** Bytes in UTF-8: the fold's caps count bytes. */
export const bytes = (s: string): number => encoder.encode(s).length;

/** Why `text` is not a valid field of at most `max` bytes, or null. */
export function fieldProblem(label: string, text: string, max: number): string | null {
  if (text.trim() === '') return `Write the ${label}.`;
  const n = bytes(text);
  return n > max ? `The ${label} is ${n} bytes; at most ${max} fit.` : null;
}

export const titleProblem = (t: string): string | null => fieldProblem('title', t, LIMITS.title);
export const rulingTextProblem = (t: string): string | null => fieldProblem('text', t, LIMITS.ruling);

/** A decision or proposal form's first problem, or null. */
export const rulingProblem = (title: string, text: string): string | null => titleProblem(title) ?? rulingTextProblem(text);

/** Bytes left in a field, negative when over. */
export const bytesLeft = (text: string, max: number): number => max - bytes(text);

/** The 40-hex commit a person typed or pasted as a link (`.../commit/<sha>`, `.../blob/<sha>/...`), lowercased, or null. */
export function commitFrom(input: string): string | null {
  const t = input.trim();
  const bare = /^[0-9a-fA-F]{40}$/.test(t) ? t : (/\/(?:commit|blob|tree)\/([0-9a-fA-F]{40})(?:[/?#]|$)/.exec(t)?.[1] ?? null);
  return bare ? bare.toLowerCase() : null;
}

export function publishProblem(input: string): string | null {
  return commitFrom(input) ? null : 'Enter a 40-character commit id, or a link to a commit.';
}

/** The decisions a publish ticks by default: every current one no published commit covers yet. */
export const defaultCovers = (page: Pick<FeaturePage, 'current'> & { light: Pick<FeatureLight, 'uncovered'> }): number[] => [...page.light.uncovered];

/** Rulings that a spec commit may name as covered: every ruling, as the fold takes superseded ones too. */
export const coverable = (page: Pick<FeaturePage, 'rulings'>): number[] => page.rulings.map((r) => r.n);

/** What a button shows: whether it is enabled and, when not, the reason in words for a title and a described-by. */
export interface Control {
  enabled: boolean;
  reason: string;
}

export type ControlName = 'commit' | 'supersede' | 'accept' | 'reject' | 'publish' | 'propose' | 'comment' | 'resolve' | 'close' | 'reopen' | 'retry';

const ENABLED: Control = { enabled: true, reason: '' };
const no = (reason: string): Control => ({ enabled: false, reason });

export const REASONS = {
  signedOut: 'Sign in to act.',
  checking: 'Checking what you may do.',
  decider: 'Only the owner or a decider can commit a decision.',
  deciderGeneral: 'Only the owner or a decider can do this.',
  closed: 'This feature is closed.',
  reviewer: 'Only a reviewer or above can do this.',
  ownerOrAdmin: 'Only the owner or an admin can do this.',
  reserved: 'An accepted proposal is waiting for its decision. Commit that first.',
  rulingCap: `This feature already holds ${LIMITS.rulings} current decisions. Supersede one instead.`,
  entryCap: `The thread holds its most, ${LIMITS.entries} entries.`,
  proposalCap: `This feature holds its most proposals, ${LIMITS.proposals}.`,
  noViewer: 'The tracker did not say what you may do. Reload the page.',
} as const;

/** What the signed-in person's tracker read allows. `viewer` is null when signed out or before the read answers. */
export interface ControlContext {
  signedIn: boolean;
  /** True while the tracker's page read is on its way. */
  checking: boolean;
  viewer: Viewer | null;
}

/**
 * Whether each button is enabled, from the checks the tracker's routes run: the viewer's `decide` is
 * `may_decide` (owner, admin, or a decider whose grant covers the repo), `close` is owner or admin, `propose`
 * is a reviewer or above. The fold's own refusals that the page can see (closed, a reserved number, a cap)
 * disable the same buttons. The server is still the authority: a button enabled here can be refused.
 */
export function controls(page: FeaturePage, ctx: ControlContext): Record<ControlName, Control> {
  const open = page.closed === null;
  const v = ctx.viewer;
  const base = (allowed: boolean | undefined, why: string): Control => {
    if (!ctx.signedIn) return no(REASONS.signedOut);
    if (!v) return no(ctx.checking ? REASONS.checking : REASONS.noViewer);
    return allowed ? ENABLED : no(why);
  };
  const live = (c: Control): Control => (c.enabled && !open ? no(REASONS.closed) : c);
  const decide = (why: string = REASONS.deciderGeneral) => live(base(v?.decide, why));
  const commitReady = (c: Control, supersede: boolean): Control => {
    if (!c.enabled) return c;
    if (page.reserved !== null && supersede) return no(REASONS.reserved);
    if (!supersede && page.reserved === null && page.current.length >= LIMITS.rulings) return no(REASONS.rulingCap);
    return c;
  };
  return {
    commit: commitReady(decide(REASONS.decider), false),
    supersede: commitReady(decide(REASONS.decider), true),
    accept: ((c) => (c.enabled && page.reserved !== null ? no(REASONS.reserved) : c.enabled && page.current.length >= LIMITS.rulings ? no(REASONS.rulingCap) : c))(decide()),
    reject: decide(),
    publish: decide(),
    resolve: decide(),
    propose: ((c) => (c.enabled && page.proposals.length >= LIMITS.proposals ? no(REASONS.proposalCap) : c))(live(base(v?.propose, REASONS.reviewer))),
    comment: ((c) => (c.enabled && page.thread.length >= LIMITS.entries ? no(REASONS.entryCap) : c))(live(base(v?.comment, REASONS.reviewer))),
    // Closing is refused on a closed feature, and reopening is the one record a closed feature takes.
    close: live(base(v?.close, REASONS.ownerOrAdmin)),
    reopen: base(v?.close, REASONS.ownerOrAdmin),
    retry: live(base(v?.retry, REASONS.ownerOrAdmin)),
  };
}

/** Retry is for a failed write-back that has retries left; shown to everyone, enabled by `controls`. */
export function retryable(w: WriteBack): boolean {
  return w.state.state === 'failed' && (w.retries ?? 0) < LIMITS.retries;
}

/** The Retry button for a ruling's write-back: null unless it failed and the viewer is the owner or an admin. */
export function retryControl(page: FeaturePage, w: WriteBack | undefined, ctx: ControlContext): Control | null {
  if (!w || w.state.state !== 'failed' || !ctx.viewer?.retry) return null;
  const c = controls(page, ctx).retry;
  if (c.enabled && !retryable(w)) return no(`Already retried ${LIMITS.retries} times.`);
  return c;
}

export interface RulingRow {
  ruling: Ruling;
  current: boolean;
  /** The newest decision that replaced it, for a struck-through one. */
  replacement: Ruling | null;
  /** The Supersede button of a current decision. */
  supersede: Control | null;
  writeback: WriteBack | undefined;
  retry: Control | null;
}

/** Every decision with its buttons, current ones first in number order, then the replaced ones. */
export function rulingRows(page: FeaturePage, ctx: ControlContext): RulingRow[] {
  const c = controls(page, ctx);
  const back = new Map(page.writebacks.map((w) => [w.ruling, w]));
  const rows = page.rulings.map((ruling): RulingRow => {
    const current = !ruling.superseded_by;
    return {
      ruling,
      current,
      replacement: current ? null : replacedBy(page.rulings, ruling),
      supersede: current ? c.supersede : null,
      writeback: back.get(ruling.n),
      retry: retryControl(page, back.get(ruling.n), ctx),
    };
  });
  return [...rows.filter((r) => r.current), ...rows.filter((r) => !r.current)];
}

export interface ProposalRow {
  proposal: Proposal;
  open: boolean;
  accept: Control;
  reject: Control;
  source: string;
  flag: string;
  /** The decision an accepted proposal became. */
  became: number | null;
}

/** Open proposals first, oldest first, then the decided ones. */
export function proposalRows(page: FeaturePage, ctx: ControlContext): ProposalRow[] {
  const c = controls(page, ctx);
  const rows = page.proposals.map((proposal): ProposalRow => ({ proposal, open: isOpen(proposal), accept: c.accept, reject: c.reject, source: proposalSource(proposal), flag: sourceFlag(proposal), became: acceptedAs(proposal) }));
  return [...rows.filter((r) => r.open), ...rows.filter((r) => !r.open)];
}

/** The write-back line for a ruling: what happened to the upstream comment, in words. */
export function writebackText(w: WriteBack | undefined): string {
  if (!w) return '';
  if (w.state.state === 'posted') return 'Posted to the upstream issue';
  if (w.state.state === 'queued') return 'Waiting to be posted upstream';
  return `Not posted upstream: ${w.state.why}${w.retries ? ` (retried ${w.retries} of ${LIMITS.retries})` : ''}`;
}

/** A ruling's place in the supersede chain, from its newest to its oldest, e.g. D3 replaced D1. */
export function chainOf(rulings: readonly Ruling[], n: number): Ruling[] {
  const by = new Map(rulings.map((r) => [r.n, r]));
  const out: Ruling[] = [];
  for (let r = by.get(n); r && out.length <= rulings.length; r = r.supersedes ? by.get(r.supersedes) : undefined) out.push(r);
  return out;
}

/** The ruling that finally replaced `r`, following `superseded_by` to the current one. */
export function replacedBy(rulings: readonly Ruling[], r: Ruling): Ruling | null {
  const by = new Map(rulings.map((x) => [x.n, x]));
  let at: Ruling | undefined = r;
  for (let steps = 0; at?.superseded_by && steps <= rulings.length; steps++) at = by.get(at.superseded_by);
  return at && at !== r ? at : null;
}

/** An open proposal as the page words its source: who suggested it, with an upstream comment's author named. */
export function proposalSource(p: Proposal): string {
  const s = p.source;
  if (!s) return `proposed by ${p.by}`;
  if (s.kind === 'agent') return `proposed by agent ${s.agent} while working ${s.item}`;
  return `from a comment by ${s.author} on ${s.repo}#${s.issue}${s.marked_by ? `, marked by ${s.marked_by}` : ''}`;
}

/** A flag on an upstream proposal whose source changed since it was read. */
export function sourceFlag(p: Proposal): string {
  if (p.source_change?.state === 'removed') return 'Source removed. The text below is the copy read.';
  if (p.source_change?.state === 'edited') return 'Source edited since it was read. The text below is the copy read.';
  return '';
}

export const isOpen = (p: Proposal): boolean => p.state === 'open';
export const acceptedAs = (p: Proposal): number | null => (typeof p.state === 'object' ? p.state.accepted.ruling : null);

/** Thread entries in order with replies grouped under what they answer, as one flat list with a depth. */
export function threadRows(thread: readonly ThreadEntry[]): { entry: ThreadEntry; depth: number }[] {
  const depth = new Map<number, number>();
  return thread.map((entry) => {
    const d = entry.reply_to ? Math.min((depth.get(entry.reply_to) ?? 0) + 1, 3) : 0;
    depth.set(entry.n, d);
    return { entry, depth: d };
  });
}

/** What a feature's work looks like by stage, in the order an item moves: counts only, for the summary line. */
export function workSummary(items: readonly FeatureItem[], light: FeatureLight): string {
  const work = items.filter((i) => i.work !== 'split' && i.work !== 'spec_update' && i.work !== 'rework' && i.work !== 'analysis');
  if (!work.length) return 'No work yet';
  const done = work.filter((i) => !light.not_done.includes(i.id)).length;
  return `${done} of ${work.length} done`;
}

/** The stale label an item carries: which decision made it stale and the rework that redoes it, or ''. */
export function staleText(i: Pick<FeatureItem, 'stale'>): string {
  if (!i.stale) return '';
  const by = i.stale.ruling ? `by D${i.stale.ruling}` : 'by hand';
  return `STALE (${by}), rework ${i.stale.rework}`;
}

// The tracker's routes a feature button sends. Each takes the viewer's own token, so the page can do no more than curl could.
const PATH = '/v1/work/features';

export const featureGet = (feature: string): Request => ({ path: `${PATH}/get`, body: { feature } });

/** The open features the caller owns, holds work under or may decide, as the tracker answers. */
export const featureMine = (): Request => ({ path: `${PATH}/mine`, body: {} });

/** The ids and whether the tracker cut the list short, or null for an answer this build does not read. */
export function parseMine(body: unknown): { ids: string[]; truncated: boolean } | null {
  const b = body as { features?: unknown; truncated?: unknown } | null;
  if (!b || !Array.isArray(b.features) || !b.features.every((x) => typeof x === 'string')) return null;
  return { ids: b.features as string[], truncated: b.truncated === true };
}

export function commitRequest(feature: string, a: { title: string; text: string; version: number; affects: string[]; fromProposal?: number | null }): Request {
  const body: Record<string, unknown> = { feature, title: a.title.trim(), text: a.text.trim(), expected_version: a.version };
  if (a.affects.length) body.affects = a.affects;
  if (a.fromProposal) body.from_proposal = a.fromProposal;
  return { path: `${PATH}/rulings/commit`, body };
}

export function supersedeRequest(feature: string, a: { supersedes: number; title: string; text: string; version: number; affects: string[] }): Request {
  const body: Record<string, unknown> = { feature, supersedes: a.supersedes, title: a.title.trim(), text: a.text.trim(), expected_version: a.version };
  if (a.affects.length) body.affects = a.affects;
  return { path: `${PATH}/rulings/supersede`, body };
}

export function proposeRequest(feature: string, a: { title: string; text: string; section?: string }): Request {
  const body: Record<string, unknown> = { feature, title: a.title.trim(), text: a.text.trim() };
  if (a.section?.trim()) body.section = a.section.trim();
  return { path: `${PATH}/rulings/propose`, body };
}

export function acceptRequest(feature: string, a: { proposal: number; version: number; text?: string; affects?: string[] }): Request {
  const body: Record<string, unknown> = { feature, proposal: a.proposal, expected_version: a.version };
  if (a.text !== undefined) body.text = a.text.trim();
  if (a.affects?.length) body.affects = a.affects;
  return { path: `${PATH}/proposals/accept`, body };
}

export function rejectRequest(feature: string, proposal: number, reason: string): Request {
  return { path: `${PATH}/proposals/reject`, body: { feature, proposal, reason: reason.trim() } };
}

export function publishRequest(feature: string, input: string, covers: number[], resplit = false): Request | string {
  const commit = commitFrom(input);
  if (!commit) return 'Enter a 40-character commit id, or a link to a commit.';
  const body: Record<string, unknown> = { feature, commit, covers: [...covers].sort((a, b) => a - b) };
  if (resplit) body.resplit = true;
  return { path: `${PATH}/spec/publish`, body };
}

export function threadRequest(feature: string, a: { kind: 'comment' | 'question'; text: string; replyTo?: number | null }): Request {
  const body: Record<string, unknown> = { feature, kind: a.kind, text: a.text.trim() };
  if (a.replyTo) body.reply_to = a.replyTo;
  return { path: `${PATH}/thread`, body };
}

export const resolveRequest = (feature: string, entry: number): Request => ({ path: `${PATH}/thread/resolve`, body: { feature, entry } });

export function closeRequest(feature: string, reopen: boolean, reason: string): Request {
  return { path: `${PATH}/${reopen ? 'reopen' : 'close'}`, body: { feature, reason: reason.trim() } };
}

export const retryRequest = (feature: string, ruling: number): Request => ({ path: `${PATH}/rulings/writeback/retry`, body: { feature, ruling } });

/** The tracker's words for the refusals a feature button meets, by the `why` it sends. */
const WHY: Readonly<Record<string, string>> = {
  rulings_moved: 'Decisions changed while you were writing. Review and commit again.',
  not_current: 'That decision was already replaced. The list shows what is current now.',
  proposal_closed: 'Someone already accepted or rejected that proposal.',
  feature_closed: 'This feature is closed.',
  decider_required: 'Only the owner or a decider can do this.',
  reviewer_required: 'Only a reviewer or above can do this.',
  owner_or_admin_required: 'Only the owner or an admin can do this.',
  too_many_rulings: `This feature already holds ${LIMITS.rulings} current decisions.`,
  limit_reached: 'A limit on this feature is reached.',
  bad_spec: 'The tracker would not take that commit or the decisions it covers.',
  bad_affects: 'One of the items to mark stale is not one this feature has built.',
  no_change: 'That changes nothing.',
  bad_number: 'The decision numbers moved. Review and try again.',
  unknown_entry: 'That entry is no longer there.',
  triager_required: 'Only a triager or above can create a feature.',
  admin_required: 'Only an admin can change the owner.',
  over_ceiling: 'That is over what a feature may hold: 200 items, depth 6.',
  budget_not_raised: 'The budget only goes up. Give a number above the current one.',
  unknown_repo: 'That repo is not one this team works in.',
  bad_path: 'A path is plain folders and a file name: no .., no leading slash, no backslash.',
  duplicate: 'That is already there.',
  cycle: 'That would make two items wait for each other.',
  outside_feature: 'That item is not under this feature.',
  unknown_doc: 'That artifact is no longer linked.',
  feature_item: 'The feature itself cannot be linked. Pick one of its items.',
  unknown_commit: 'That commit is not one this feature published.',
  no_copy: 'Ingest has not stored a copy of that commit yet.',
  not_a_feature: 'That is not a feature.',
  missing_field: 'Something the tracker needs is missing.',
  over_budget: 'The feature’s budget cannot pay for it.',
  format: 'The log is at an older format. A person raises it first.',
  not_yet: 'This tracker cannot accept a link to code yet: it is older than the code index.',
  rate_limited: 'Too many searches. Wait a minute and search again.',
  viewer_required: 'Only a viewer and above can search the code.',
  no_such_slice: 'The tracker does not hold that part of the call graph. Read the page again.',
  too_long: 'A field is longer than the tracker takes.',
  spec_unread: 'Ingest has not read that commit of the spec since the readiness gate came in. Publish the commit it read last, or wait for it to read this one.',
  unproven: 'A section of the spec states a requirement and names no proof. Name a check or a holdout scenario in its kbl marker.',
  unknown_proof: 'The spec names a holdout scenario this feature does not have. Add the scenario or fix the name.',
  no_plan: 'That is not a plan waiting for approval. Read the page again.',
};

/** What a person reads for a refused or failed write: the plain sentence for a known `why`, then the tracker's own words. */
export function refusalText(o: Exclude<Outcome, { status: 'ok' }>): string {
  if (o.status === 'failed') return plain(o.reason);
  const known = WHY[o.why];
  return plain(known && !o.reason.includes(known) ? `${known} (${o.reason})` : o.reason);
}

/** The decisions `rulings_moved` carries back, as the tracker's refusal body gives them. */
export function movedRulings(body: unknown): { version: number; rulings: Ruling[]; current: number[] } | null {
  const b = body as { why?: unknown; version?: unknown; rulings?: unknown; current?: unknown } | null;
  if (b?.why !== 'rulings_moved' || typeof b.version !== 'number' || !Array.isArray(b.rulings) || !Array.isArray(b.current)) return null;
  return { version: b.version, rulings: plainDeep(b.rulings as Ruling[]), current: b.current as number[] };
}

/** Reads the tracker's page read: the viewer, the built items and the version, or null for a body this page does not read. */
export function parseTrackerPage(body: unknown): TrackerPage | null {
  const b = body as { viewer?: Partial<Viewer>; built?: unknown; version?: unknown } | null;
  const v = b?.viewer;
  if (!v || typeof v.person !== 'string' || typeof v.role !== 'string' || typeof b?.version !== 'number') return null;
  const flag = (x: unknown) => x === true;
  const built = Array.isArray(b.built) ? (b.built as BuiltItem[]).filter((i) => typeof i?.id === 'string') : [];
  return plainDeep({ viewer: { person: v.person, role: v.role, owner: flag(v.owner), decide: flag(v.decide), comment: flag(v.comment), propose: flag(v.propose), close: flag(v.close), retry: flag(v.retry) }, built, version: b.version });
}

/** The fold's rows as the list takes them, or [] for text this build does not read. */
export function parseRows(json: string): FeatureRow[] {
  try {
    const rows: unknown = JSON.parse(json);
    return Array.isArray(rows) ? plainDeep(rows as FeatureRow[]) : [];
  } catch {
    return [];
  }
}

/** The page's data, or null for no such feature. */
export function parsePage(json: string): FeaturePage | null {
  try {
    const page: unknown = JSON.parse(json);
    return page && typeof page === 'object' ? plainDeep(page as FeaturePage) : null;
  } catch {
    return null;
  }
}

/** The outcome of a call's status and body, with a 403 that names a role read as a refusal, not a bad token. */
export function featureOutcome(status: number | null, body: unknown, network = ''): Outcome {
  const o = outcome(status, body, network);
  const why = (body as { why?: unknown } | null)?.why;
  if (o.status === 'refused' && status === 403 && typeof why === 'string') return { status: 'refused', why, reason: o.reason };
  return o;
}

/**
 * What the viewer's permissions on a feature depend on in the log: who owns it and whether it is closed. When
 * another person's record changes either, the tracker is asked again, so a button follows without a click.
 */
export const viewerStamp = (page: Pick<FeaturePage, 'id' | 'owner' | 'closed'>): string => `${page.id}|${page.owner}|${page.closed ? 'closed' : 'open'}`;

/**
 * `run` that ignores a call while an earlier one is still out or `busy` says its result is up. A key pressed twice
 * before the first answer must not open the same panel twice.
 */
export function onceAtATime<A extends unknown[]>(busy: () => boolean, run: (...args: A) => Promise<void>): (...args: A) => Promise<void> {
  let running = false;
  return async (...args) => {
    if (running || busy()) return;
    running = true;
    try {
      await run(...args);
    } finally {
      running = false;
    }
  };
}
