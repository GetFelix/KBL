// The forms that create a feature and change one: what each field takes, the request each sends, and who may.
// The limits are the tracker's (core/src/work.rs), so a form refuses what the fold would.
import { REASONS, bytes, type Control, type ControlContext, type FeaturePage } from './features.ts';
import type { Request } from './writes.ts';

export const FORM_LIMITS = {
  /** MAX_TITLE, bytes. */
  title: 4096,
  /** MAX_FEATURE_FIELD: source, repo, path and upstream, bytes. */
  field: 256,
  /** MAX_FEATURE_ITEMS and the default a feature gets. */
  items: 200,
  defaultItems: 60,
  /** MAX_FEATURE_DEPTH and the default. */
  depth: 6,
  defaultDepth: 4,
} as const;

const PATH = '/v1/work/features';

/** What the tracker said of the caller on `features/mine`: whether they may create a feature, and their role. */
export interface CreateRight {
  create: boolean;
  role: string | null;
}

/** The connected sources the form offers: each vendor once, with the repos connected under it. */
export interface SourceChoices {
  vendors: string[];
  repos: Record<string, string[]>;
}

/** Reads the `create` and `role` the tracker adds to `features/mine`. Null when a tracker that predates them answered. */
export function parseCreateRight(body: unknown): CreateRight | null {
  const b = body as { create?: unknown; role?: unknown } | null;
  if (typeof b?.create !== 'boolean') return null;
  return { create: b.create, role: typeof b.role === 'string' ? b.role : null };
}

/** Reads `GET /v1/teams/{team}/sources`: ids like `github:GetFelix/felix` with their vendor. Null for a body it cannot read. */
export function parseSources(body: unknown): { rows: { source: string; vendor: string }[]; next: string | null } | null {
  const b = body as { sources?: unknown; next?: unknown } | null;
  if (!b || !Array.isArray(b.sources)) return null;
  const rows: { source: string; vendor: string }[] = [];
  for (const r of b.sources as { source?: unknown; vendor?: unknown }[]) {
    if (typeof r?.source !== 'string') continue;
    const vendor = typeof r.vendor === 'string' && r.vendor ? r.vendor : r.source.split(':')[0]!;
    rows.push({ source: r.source, vendor });
  }
  return { rows, next: typeof b.next === 'string' && b.next ? b.next : null };
}

export function sourceChoices(rows: readonly { source: string; vendor: string }[]): SourceChoices {
  const repos: Record<string, string[]> = {};
  for (const { source, vendor } of rows) {
    const at = source.indexOf(':');
    (repos[vendor] ??= []).push(at < 0 ? source : source.slice(at + 1));
  }
  return { vendors: Object.keys(repos).sort(), repos };
}

/** A feature's source is the vendor word (`github`); with no connected source the tracker's own default is all there is. */
export const DEFAULT_SOURCE = 'github';

/** Whether the viewer may create a feature, and the line to show when not. */
export function createNotice(signedIn: boolean, right: CreateRight | null | string): string | null {
  if (!signedIn) return 'Sign in as a triager or above to create a feature.';
  if (right === null) return 'Checking what you may do.';
  if (typeof right === 'string') return `Could not read what you may do: ${right}`;
  if (right.create) return null;
  return 'Only a triager or above can create a feature. Ask one of your team to make it, or ask an admin for the triager role.';
}

const plainSegment = (s: string): boolean => s !== '' && s.trim() === s && !/[\p{Cc}#\\\s]/u.test(s) && s !== '.' && s !== '..';

/** A repo as its vendor writes it: OWNER/NAME for GitHub, with the same shape rules the tracker uses for a source. Null if fine. */
export function repoProblem(vendor: string, repo: string): string | null {
  const r = repo.trim();
  if (!r) return 'Write the repo, as OWNER/NAME.';
  if (bytes(r) > FORM_LIMITS.field) return `The repo is ${bytes(r)} bytes; at most ${FORM_LIMITS.field}.`;
  const segments = r.split('/');
  const shape = vendor === 'gitlab' ? 'GROUP/PROJECT' : 'OWNER/NAME';
  const ok = vendor === 'gitlab' ? segments.length >= 2 : segments.length === 2;
  return ok && segments.every(plainSegment) ? null : `The repo is ${shape}, with no spaces.`;
}

/** An optional count: empty is "not given", else a whole number from 1 to `max`. */
function count(raw: string, max: number, what: string): { value?: number; problem?: string } {
  const t = raw.trim();
  if (!t) return {};
  if (!/^\d+$/.test(t)) return { problem: `${what} is a whole number from 1 to ${max}.` };
  const n = Number(t);
  return n >= 1 && n <= max ? { value: n } : { problem: `${what} is a whole number from 1 to ${max}.` };
}

export type FormField = 'title' | 'source' | 'repo' | 'owner' | 'upstream' | 'items' | 'depth' | 'path';

/** The first thing wrong with a form, and the field it is on. */
export interface Invalid {
  field: FormField;
  problem: string;
}

export interface NewFeatureForm {
  title: string;
  source: string;
  repo: string;
  owner: string;
  upstream: string;
  items: string;
  depth: string;
}

const name = (raw: string): string => raw.trim();

function ownerProblem(owner: string): string | null {
  const o = name(owner);
  if (!o) return 'Name the owner.';
  if (bytes(o) > FORM_LIMITS.field || /\s/.test(o)) return 'The owner is a person of the team, a name with no spaces.';
  return null;
}

/** The create request, or what is wrong. Items and depth are left out when empty so the tracker's defaults apply. */
export function newFeatureRequest(f: NewFeatureForm): { request: Request } | Invalid {
  const title = f.title.trim();
  if (!title) return { field: 'title', problem: 'Write the title.' };
  if (bytes(title) > FORM_LIMITS.title) return { field: 'title', problem: `The title is ${bytes(title)} bytes; at most ${FORM_LIMITS.title}.` };
  const source = f.source.trim();
  if (!source || bytes(source) > FORM_LIMITS.field || /[\s:/]/.test(source)) return { field: 'source', problem: 'Pick the source the repo is read through.' };
  const repo = repoProblem(source, f.repo);
  if (repo) return { field: 'repo', problem: repo };
  const owner = ownerProblem(f.owner);
  if (owner) return { field: 'owner', problem: owner };
  const upstream = f.upstream.trim();
  if (f.upstream !== '' && !upstream) return { field: 'upstream', problem: 'Leave the upstream issue empty, or write its id.' };
  if (bytes(upstream) > FORM_LIMITS.field) return { field: 'upstream', problem: `The upstream issue is ${bytes(upstream)} bytes; at most ${FORM_LIMITS.field}.` };
  const items = count(f.items, FORM_LIMITS.items, 'Items');
  if (items.problem) return { field: 'items', problem: items.problem };
  const depth = count(f.depth, FORM_LIMITS.depth, 'Depth');
  if (depth.problem) return { field: 'depth', problem: depth.problem };
  const body: Record<string, unknown> = { title, source, repo: f.repo.trim(), owner: name(f.owner) };
  if (upstream) body.upstream = upstream;
  if (items.value !== undefined) body.items = items.value;
  if (depth.value !== undefined) body.max_depth = depth.value;
  return { request: { path: PATH, body } };
}

/** The new feature's id from the tracker's answer (`item`), or null. */
export const createdId = (body: unknown): string | null => {
  const item = (body as { item?: unknown } | null)?.item;
  return typeof item === 'string' && item ? item : null;
};

export function linkSpecRequest(feature: string, vendor: string, repo: string, path: string): { request: Request } | Invalid {
  const r = repoProblem(vendor, repo);
  if (r) return { field: 'repo', problem: r };
  const p = path.trim();
  if (!p) return { field: 'path', problem: 'Write the path of the spec file in the repo.' };
  if (bytes(p) > FORM_LIMITS.field) return { field: 'path', problem: `The path is ${bytes(p)} bytes; at most ${FORM_LIMITS.field}.` };
  if (p.startsWith('/')) return { field: 'path', problem: 'The path is inside the repo, so it does not start with a slash.' };
  return { request: { path: `${PATH}/spec/link`, body: { feature, repo: repo.trim(), path: p } } };
}

export function ownerRequest(feature: string, owner: string, current: string): { request: Request } | Invalid {
  const problem = ownerProblem(owner);
  if (problem) return { field: 'owner', problem };
  if (name(owner) === current) return { field: 'owner', problem: `${current} already owns this feature.` };
  return { request: { path: `${PATH}/owner`, body: { feature, owner: name(owner) } } };
}

/** Raising the budget: at least one of items or depth, each within the ceiling. The tracker refuses a lower number. */
export function budgetRequest(feature: string, itemsRaw: string, depthRaw: string): { request: Request } | Invalid {
  const items = count(itemsRaw, FORM_LIMITS.items, 'Items');
  if (items.problem) return { field: 'items', problem: items.problem };
  const depth = count(depthRaw, FORM_LIMITS.depth, 'Depth');
  if (depth.problem) return { field: 'depth', problem: depth.problem };
  if (items.value === undefined && depth.value === undefined) return { field: 'items', problem: 'Give a new item count, a new depth, or both.' };
  const body: Record<string, unknown> = { feature };
  if (items.value !== undefined) body.items = items.value;
  if (depth.value !== undefined) body.max_depth = depth.value;
  return { request: { path: `${PATH}/budget`, body } };
}

export const isInvalid = (r: { request: Request } | Invalid): r is Invalid => 'problem' in r;

export interface FormControls {
  linkSpec: Control;
  owner: Control;
  budget: Control;
}

const no = (reason: string): Control => ({ enabled: false, reason });
const yes: Control = { enabled: true, reason: '' };

/**
 * Who may use the three forms, from the tracker's own checks: linking a spec is the deciders' (`decide`), raising
 * the budget is the owner's or an admin's (`close`), and changing the owner is an admin's (`role`).
 */
export function formControls(page: FeaturePage, ctx: ControlContext): FormControls {
  const v = ctx.viewer;
  const gate = (allowed: boolean | undefined, why: string): Control => {
    if (!ctx.signedIn) return no(REASONS.signedOut);
    if (!v) return no(ctx.checking ? REASONS.checking : REASONS.noViewer);
    if (page.closed) return no(REASONS.closed);
    return allowed ? yes : no(why);
  };
  const admin = v?.role === 'admin' || v?.role === 'org_admin';
  return {
    linkSpec: gate(v?.decide, REASONS.deciderGeneral),
    owner: gate(admin, 'Only an admin can change the owner.'),
    budget: gate(v?.close, REASONS.ownerOrAdmin),
  };
}

/** Publishing needs a linked spec: when the button would be on but nothing is linked, it says to link one. */
export function publishControl(c: Control, page: Pick<FeaturePage, 'spec'>): Control {
  return c.enabled && !page.spec ? no('Link the spec file first. Publish needs one.') : c;
}

/** The people a form can suggest as owner: the viewer, then everyone the log names, once each. */
export function knownPeople(viewer: string | null, owners: readonly string[], assignees: readonly string[]): string[] {
  const seen = new Set<string>();
  for (const p of [viewer ?? '', ...owners, ...assignees]) if (p) seen.add(p);
  return [...seen];
}
