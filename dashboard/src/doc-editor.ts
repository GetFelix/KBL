// What the artifact editor decides without a page (docs/design/spec-editor.md#the-editor): who may edit, the bounds on
// the text, the problems list, and the draft kept in the tab. No DOM, so it is tested alone. The text never goes to the
// tracker from here: saving is the next step, and a draft lives in this tab's sessionStorage and nowhere else.
import { HIDDEN } from './doc-markdown.ts';
import { REASONS, type DocKind, type DocRow, type DocsPage } from './feature-docs.ts';
import type { Control } from './features.ts';

/** The save bound of the design: 256 KiB of UTF-8, the same as a spec copy. */
export const EDIT_MAX_BYTES = 256 * 1024;
/** More problems than this are summarized, so one bad file cannot fill the page. */
export const MAX_PROBLEMS = 50;

export const MARKDOWN_KINDS: ReadonlySet<DocKind> = new Set(['spec', 'design', 'component']);
export const hasPreview = (kind: DocKind): boolean => MARKDOWN_KINDS.has(kind);

export const EDITOR_REASONS = {
  readOnly: 'Only a triager or above can edit and save an artifact.',
  save: 'Saving as a pull request is not available yet. Your draft stays in this tab.',
} as const;

export interface EditorContext {
  signedIn: boolean;
  checking: boolean;
  page: DocsPage | null;
}

/** Whether this person may change the text, and whether the save button can act. Saving is the next step, so it never can. */
export function editorControls(c: EditorContext): { edit: Control; save: Control } {
  const no = (reason: string) => ({ edit: { enabled: false, reason }, save: { enabled: false, reason } });
  if (!c.signedIn) return no(REASONS.signedOut);
  if (!c.page) return no(c.checking ? REASONS.checking : REASONS.noViewer);
  if (c.page.closed) return no(REASONS.closed);
  if (!c.page.viewer.wire) return no(EDITOR_REASONS.readOnly);
  return { edit: { enabled: true, reason: '' }, save: { enabled: false, reason: EDITOR_REASONS.save } };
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

/** Keeps the draft, or removes it when the text is back to what it was. False when the tab would not keep it. */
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

export function dropDraft(store: DraftStore, key: string): void {
  try {
    store.removeItem(key);
  } catch {
    // Nothing was kept.
  }
}

/** Indent for the Tab key when a person turns that on: two spaces, or the selected lines. */
export const INDENT = '  ';
