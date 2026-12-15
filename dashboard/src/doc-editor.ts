// What the artifact editor decides without a page (docs/design/spec-editor.md#the-editor): who may edit and save, the
// bounds on the text, the problems list, and the draft kept in this browser. No DOM, so it is tested alone. The text goes
// to the tracker only when the person saves; until then, and after, the draft lives in this browser's localStorage, so
// closing the tab does not lose it. Signing out removes every draft.
import { HIDDEN } from './doc-markdown.ts';
import { REASONS, SAVE_OFF, savePlan, type DocKind, type DocRow, type DocsPage } from './feature-docs.ts';
import type { Control, ControlContext, FeaturePage } from './features.ts';

/** The save bound of the design: 256 KiB of UTF-8, the same as a spec copy. */
export const EDIT_MAX_BYTES = 256 * 1024;
/** More problems than this are summarized, so one bad file cannot fill the page. */
export const MAX_PROBLEMS = 50;

export const MARKDOWN_KINDS: ReadonlySet<DocKind> = new Set(['spec', 'design', 'component']);
/** Markdown kinds preview as a page; a model previews as its fields and references, an API as its endpoints, a flow as its steps in list form until the drawn diagram is built. */
export const hasPreview = (kind: DocKind): boolean => MARKDOWN_KINDS.has(kind) || kind === 'model' || kind === 'api' || kind === 'flow';
/** A model and an API have a form: other kinds are edited as text. */
export const hasForm = (kind: DocKind): boolean => kind === 'model' || kind === 'api';

export type EditorMode = 'text' | 'form' | 'preview';

/** The mode after `now` when the mode key is pressed: text, then form where there is one, then preview where there is one. */
export function nextMode(now: EditorMode, kind: DocKind): EditorMode {
  const order: EditorMode[] = ['text', ...(hasForm(kind) ? ['form' as const] : []), ...(hasPreview(kind) ? ['preview' as const] : [])];
  return order[(order.indexOf(now) + 1) % order.length];
}

export const EDITOR_REASONS = {
  readOnly: 'Only a triager or above can edit and save an artifact.',
  noBase: 'Ingest has not read this artifact yet, so there is no commit to base a pull request on. Your draft stays in this browser.',
  empty: 'The text is empty. Open a copy of the file first: saving an empty text would empty the file.',
  tooLarge: 'The text is over 256 KiB, the most a save holds.',
  pending: 'A save of this artifact is under way. Wait for it to end, then save again.',
} as const;

export interface EditorContext {
  signedIn: boolean;
  checking: boolean;
  page: DocsPage | null;
  /** The fold's feature page and what the tracker says the viewer may do on it, for the margin of a Markdown text. */
  feature?: FeaturePage | null;
  decide?: ControlContext;
}

/** Whether this person may change the text, and whether the tracker would take a save from them at all. */
export function editorControls(c: EditorContext): { edit: Control; save: Control } {
  const no = (reason: string) => ({ edit: { enabled: false, reason }, save: { enabled: false, reason } });
  if (!c.signedIn) return no(REASONS.signedOut);
  if (!c.page) return no(c.checking ? REASONS.checking : REASONS.noViewer);
  if (c.page.closed) return no(REASONS.closed);
  if (!c.page.viewer.wire) return no(EDITOR_REASONS.readOnly);
  const v = c.page.viewer;
  const save = v.save ? { enabled: true, reason: '' } : { enabled: false, reason: SAVE_OFF[v.saveOff] ?? SAVE_OFF.not_configured! };
  return { edit: { enabled: true, reason: '' }, save };
}

/** Whether Save can act on this doc and text now, with the sentence that says why not. The route decides again. */
export function saveControl(c: EditorContext, d: DocRow, person: string, text: string): Control {
  const e = editorControls(c);
  if (!e.edit.enabled) return e.edit;
  if (!e.save.enabled) return e.save;
  if (d.save?.state === 'pending') return { enabled: false, reason: EDITOR_REASONS.pending };
  if (!savePlan(d, person)) return { enabled: false, reason: EDITOR_REASONS.noBase };
  if (!text.trim()) return { enabled: false, reason: EDITOR_REASONS.empty };
  if (byteLength(text) > EDIT_MAX_BYTES) return { enabled: false, reason: EDITOR_REASONS.tooLarge };
  return { enabled: true, reason: '' };
}

export const byteLength = (s: string): number => new TextEncoder().encode(s).length;

/** The commit the editor opened: the doc as ingest last read it, or none when it has not read it. */
export const baseOf = (d: DocRow): string => d.read?.commit ?? 'none';

/** One line saying which version the buffer is based on. */
export function openedAt(d: DocRow): string {
  return d.read ? `Based on ${d.read.commit.slice(0, 7)}, the default branch when it was last read.` : 'Ingest has not read this artifact yet, so there is no published version to base the text on.';
}

export interface Problem {
  /** 1-based; 0 for a problem of the whole file. */
  line: number;
  message: string;
  /** The repo path of a file the text names that is not linked to the feature, which the page offers to link. */
  link?: string;
}

const hex = (c: string) => `U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}`;

/** The 1-based line a character offset falls on. */
export function lineOf(text: string, offset: number): number {
  let line = 1;
  for (let i = text.indexOf('\n'); i >= 0 && i < offset; i = text.indexOf('\n', i + 1)) line++;
  return line;
}

/** The offset where a 1-based line starts, clamped to the text. */
export function offsetOfLine(text: string, line: number): number {
  let at = 0;
  for (let n = 1; n < line; n++) {
    const next = text.indexOf('\n', at);
    if (next < 0) return text.length;
    at = next + 1;
  }
  return at;
}

/** What is wrong with the text as a file of this kind. Only what can be said for certain: this is not a full validator. */
export function findProblems(text: string, kind: DocKind, path: string): Problem[] {
  const out: Problem[] = [];
  const size = byteLength(text);
  if (size > EDIT_MAX_BYTES) out.push({ line: 0, message: `The text is ${Math.ceil(size / 1024)} KiB. A save holds at most ${EDIT_MAX_BYTES / 1024} KiB.` });
  const seen = new Map<string, number>();
  for (const m of text.matchAll(HIDDEN)) {
    const code = hex(m[0]);
    seen.set(code, (seen.get(code) ?? 0) + 1);
    if (out.length < MAX_PROBLEMS) out.push({ line: lineOf(text, m.index), message: `Hidden character ${code}. It changes how the text reads without showing. Delete it unless it belongs.` });
  }
  if (/\.json$/i.test(path) && (kind === 'api' || kind === 'model') && text.trim()) {
    try {
      JSON.parse(text);
    } catch (e) {
      const m = /position (\d+)/.exec(String((e as Error).message));
      out.push({ line: m ? lineOf(text, Number(m[1])) : 0, message: `This is not valid JSON: ${String((e as Error).message).slice(0, 160)}` });
    }
  }
  if (out.length > MAX_PROBLEMS) out.length = MAX_PROBLEMS;
  return out;
}

/** The problem after `line`, wrapping to the first. Undefined when there are none. */
export function nextProblem(problems: readonly Problem[], line: number): Problem | undefined {
  const lined = problems.filter((p) => p.line > 0);
  return lined.find((p) => p.line > line) ?? lined[0];
}

/** "No problems", "1 problem" or "3 problems", as the polite announcer and the heading say it. */
export const problemCount = (n: number): string => (n === 0 ? 'No problems' : `${n} ${n === 1 ? 'problem' : 'problems'}`);

/** Text read from a file the person picked: UTF-8 only, within the bound, no NUL. */
export function decodeFile(bytes: Uint8Array): { text: string } | { error: string } {
  if (bytes.length > EDIT_MAX_BYTES) return { error: `That file is over ${EDIT_MAX_BYTES / 1024} KiB, the most an artifact holds here.` };
  let text: string;
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return { error: 'That file is not UTF-8 text.' };
  }
  return text.includes('\u0000') ? { error: 'That file is not text.' } : { text: text.replace(/^﻿/, '') };
}

/** The part of Web Storage the drafts use, so a test needs no browser. */
export interface DraftStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const DRAFT_PREFIX = 'kbl-draft:';

/** A draft belongs to a tracker, a feature, a person, an artifact and the commit it was based on. Artifact numbers restart in every feature, so the feature is part of the key. */
export const draftKey = (origin: string, feature: string, person: string, doc: number, base: string): string => `${DRAFT_PREFIX}${JSON.stringify([origin, feature, person, doc, base])}`;

/** Removes every kept draft, for sign-out. */
export function clearDrafts(store: DraftStore & { length: number; key(i: number): string | null }): void {
  try {
    const keys: string[] = [];
    for (let i = 0; i < store.length; i++) {
      const k = store.key(i);
      if (k?.startsWith(DRAFT_PREFIX)) keys.push(k);
    }
    for (const k of keys) store.removeItem(k);
  } catch {
    // Nothing was kept.
  }
}

export function loadDraft(store: DraftStore, key: string): string | null {
  try {
    const v = store.getItem(key);
    return v !== null && byteLength(v) <= EDIT_MAX_BYTES ? v : null;
  } catch {
    return null;
  }
}

/** Keeps the draft, or removes it when the text is back to what it was. False when the browser would not keep it. */
export function keepDraft(store: DraftStore, key: string, text: string, original: string): boolean {
  try {
    if (text === original) return void store.removeItem(key), true;
    // A text over the bound is not kept, and the last good draft stays as it was.
    if (byteLength(text) > EDIT_MAX_BYTES) return false;
    store.setItem(key, text);
    return true;
  } catch {
    return false;
  }
}

/** Keeps the text as the draft whatever it is, before the browser leaves for GitHub, so it is here when it comes back. */
export function holdDraft(store: DraftStore, key: string, text: string): boolean {
  try {
    if (byteLength(text) > EDIT_MAX_BYTES) return false;
    store.setItem(key, text);
    return true;
  } catch {
    return false;
  }
}

/** The address the tracker answered to approve a save at GitHub, or null for one the page will not open. */
export function authorizeUrl(body: unknown): string | null {
  const raw = (body as { authorize_url?: unknown } | null)?.authorize_url;
  if (typeof raw !== 'string') return null;
  try {
    const u = new URL(raw);
    return u.protocol === 'https:' || u.protocol === 'http:' ? u.href : null;
  } catch {
    return null;
  }
}

/** Words for a save the tracker refused before the browser left, by its `why`; '' for one with no words of its own. */
export function saveRefusal(why: string): string {
  const words: Record<string, string> = {
    rate_limited: 'You saved this a moment ago, or many times this hour. Wait a little and save again. Your draft stays in this browser.',
    save_busy: 'Too many saves are waiting on GitHub. Save again in a few minutes. Your draft stays in this browser.',
    save_off: SAVE_OFF.not_configured!,
    not_github: SAVE_OFF.not_github!,
    triager_required: SAVE_OFF.triager_required!,
    feature_closed: SAVE_OFF.feature_closed!,
    conflict: 'The pull request moved since this page read it. Reload the page and save again. Your draft stays in this browser.',
    not_your_pull_request: 'This artifact was last saved to someone else’s pull request. Reload the page and save again as a new one. Your draft stays in this browser.',
    no_pull_request: 'There is no pull request to add to yet. Reload the page and save again. Your draft stays in this browser.',
    unknown_doc: 'That artifact is no longer linked. Your draft stays in this browser.',
  };
  return words[why] ?? '';
}

export function dropDraft(store: DraftStore, key: string): void {
  try {
    store.removeItem(key);
  } catch {
    // Nothing was kept.
  }
}

/** Indent for the Tab key when a person turns that on: two spaces, or the selected lines. */
export const INDENT = '  ';

/**
 * Where the text stands, in one of four labels a person can tell apart (docs/design/kbl-builds-kbl.md, walkthrough step
 * 2): changes only in this browser, a save under way, a pull request that holds the text, and the commit of the default
 * branch ingest last read. A pull request is not the default branch: until it merges, the published commit is unchanged.
 */
export function saveLabel(d: DocRow, dirty: boolean): { kind: 'draft' | 'pending' | 'pr' | 'published' | 'none'; text: string; detail: string } {
  if (d.save?.state === 'pending') return { kind: 'pending', text: 'Save pending', detail: `${d.save.by} is saving this as a pull request; it is not on GitHub until the save ends.` };
  if (dirty) return { kind: 'draft', text: 'Draft in this browser', detail: 'Your changes are only here: not in the tracker, not on GitHub.' };
  if (d.pr && (!d.read || d.pr.head !== d.read.commit)) return { kind: 'pr', text: 'PR open', detail: `Saved to a pull request by ${d.pr.by}. The default branch keeps the published text until it merges.` };
  if (d.read) return { kind: 'published', text: `Published at ${d.read.commit.slice(0, 7)}`, detail: 'The default branch as ingest last read it.' };
  return { kind: 'none', text: 'Not read yet', detail: 'Ingest has not read this artifact, so nothing is published.' };
}

const FULL_COMMIT = /^[0-9a-f]{40}$/;

/** GitHub's comparison of the file's repo between two commits, or null when either is not a full commit or the repo is not owner/name. */
export function compareUrl(repo: string, from: string, to: string): string | null {
  if (!FULL_COMMIT.test(from) || !FULL_COMMIT.test(to) || from === to || !/^[\w.-]+\/[\w.-]+$/.test(repo)) return null;
  return `https://github.com/${repo}/compare/${from}...${to}`;
}

/**
 * Drafts this browser keeps for the same tracker, feature, person and artifact but another base commit: kept before the
 * file moved on. They are not restored on their own, since saving one would replace the file with text based on an older
 * commit and undo what changed since; the editor offers them with that said.
 */
export function otherDrafts(store: DraftStore & { length: number; key(i: number): string | null }, origin: string, feature: string, person: string, doc: number, base: string): { key: string; base: string; text: string }[] {
  const out: { key: string; base: string; text: string }[] = [];
  try {
    for (let i = 0; i < store.length; i++) {
      const k = store.key(i);
      if (!k?.startsWith(DRAFT_PREFIX)) continue;
      let parts: unknown;
      try {
        parts = JSON.parse(k.slice(DRAFT_PREFIX.length));
      } catch {
        continue;
      }
      if (!Array.isArray(parts) || parts.length !== 5) continue;
      const [o, f, p, a, b] = parts as unknown[];
      if (o !== origin || f !== feature || p !== person || a !== doc || typeof b !== 'string' || b === base) continue;
      const text = loadDraft(store, k);
      if (text !== null) out.push({ key: k, base: b, text });
    }
  } catch {
    // Nothing was kept.
  }
  return out;
}
