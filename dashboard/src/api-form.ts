// The API form (docs/design/spec-editor.md#structured-forms): what the page shows of an OpenAPI file and the changes it
// asks for. The file is read and changed by the core crate, through wasm, as the model form is: every change is a small
// replacement of the text, applied to the one text box, so undo covers form and text. The endpoint preview summarizes
// the unsaved text with the function ingest runs and derives rels with the function the fold runs, so what it shows is
// what the feature's page shows once the text is merged and read. This file holds only what is pure, so it is tested in
// node with the wasm built for node.
import type { DocRow, DocsPage, RelKind } from './feature-docs.ts';
import { docName, REL_LABEL } from './feature-docs.ts';
import type { Problem } from './doc-editor.ts';
import { coreProblems, relativePath, type TextEdit } from './model-form.ts';

/** The core's API functions, as wasm exports them: each takes and returns JSON text. */
export interface ApiCore {
  api_form(path: string, text: string): string;
  api_problems(path: string, text: string, linked: string): string;
  api_edit(path: string, text: string, edit: string): string;
  api_preview(path: string, text: string, docs: string): string;
}

export interface Schema {
  pointer: string;
  lock?: string;
  ref?: string;
  type?: string;
  type_lock?: string;
  items_type?: string;
  items_ref?: string;
  /** An inline object's property names. */
  fields: string[];
  /** Why the form will not swap this schema for a reference or a type. */
  replace_lock?: string;
}
export interface Media { media: string; pointer: string; lock?: string; schema?: Schema }
export interface Param {
  pointer: string;
  lock?: string;
  ref?: string;
  name?: string;
  in?: string;
  required: boolean;
  description?: string;
  locked?: Record<string, string>;
  schema?: Schema;
  kept: string[];
}
export interface Body { pointer: string; lock?: string; ref?: string; required: boolean; description?: string; locked?: Record<string, string>; content: Media[] }
export interface Response { status: string; pointer: string; lock?: string; ref?: string; description?: string; locked?: Record<string, string>; content: Media[] }
export interface Operation {
  method: string;
  key: string;
  pointer: string;
  lock?: string;
  summary?: string;
  operationId?: string;
  description?: string;
  locked?: Record<string, string>;
  params: Param[];
  body?: Body;
  responses: Response[];
  kept: string[];
}
export interface PathForm { path: string; pointer: string; lock?: string; params: Param[]; ops: Operation[]; kept: string[] }
export interface Shown { key: string; lines: string[]; more: number }
export interface ApiForm {
  syntax: 'json' | 'yaml';
  version?: string;
  title?: string;
  lock?: string;
  paths: PathForm[];
  shown: Shown[];
  kept: string[];
  schemas: string[];
}

/** One change, in the shape the core reads. */
export type ApiEdit =
  | { op: 'set'; pointer: string; value: unknown }
  | { op: 'remove'; pointer: string }
  | { op: 'add_operation'; path: string; method: string }
  | { op: 'remove_operation'; path: string; method: string }
  | { op: 'rename_path'; from: string; to: string }
  | { op: 'add_parameter'; at: string; name: string; in: string }
  | { op: 'add_response'; at: string; status: string }
  | { op: 'add_body'; at: string; media: string }
  | { op: 'add_content'; at: string; media: string }
  | { op: 'schema'; pointer: string; ref?: string; type?: string };

export interface Named { ref: string; path: string; doc?: number }
export interface Endpoint { key: string; summary?: string; accepts: Named[]; returns: Named[] }
export interface DerivedRel { from: number; to: number; rel: RelKind }
export interface ApiPreview { ops: Endpoint[]; rels: DerivedRel[]; unlinked: string[] }

/** The methods an operation may have, in the order the core reads them. */
export const METHODS = ['get', 'put', 'post', 'delete', 'options', 'head', 'patch', 'trace'] as const;
/** Where a parameter may be. */
export const LOCATIONS = ['query', 'header', 'path', 'cookie'] as const;
export const SCHEMA_TYPES = ['object', 'string', 'integer', 'number', 'boolean', 'array', 'null'] as const;

const READ_ERRORS: Record<string, string> = {
  bad_syntax: 'The text does not parse, so there is no form. Fix it in Text mode; the problems list says where.',
  too_large: 'The text is too large for the form. Edit it in Text mode.',
  too_deep: 'The file nests too deeply for the form. Edit it in Text mode.',
  not_text: 'The text is not plain text, so there is no form.',
  unsupported_version: 'The preview reads OpenAPI 3.x. This file names another version, or none, so nothing is derived from it yet. Set openapi to 3.1.0.',
  not_found: 'There is nothing to show yet.',
};

/** The form for the text, or a sentence saying why there is none. An empty text has none. */
export function readApiForm(core: ApiCore, path: string, text: string): { form: ApiForm } | { error: string } {
  if (!text.trim()) return { error: 'The text is empty. Open a copy of the file, or type an OpenAPI file in Text mode, and the form follows it.' };
  const r = JSON.parse(core.api_form(path, text)) as { form?: ApiForm; error?: string };
  return r.form ? { form: r.form } : { error: READ_ERRORS[r.error ?? ''] ?? 'The form cannot read this text. Edit it in Text mode.' };
}

/** The change as text, or the sentence that says why the form refused it. */
export function apiEditText(core: ApiCore, path: string, text: string, edit: ApiEdit): TextEdit | { error: string } {
  const r = JSON.parse(core.api_edit(path, text, JSON.stringify(edit))) as TextEdit & { error?: string };
  return typeof r.error === 'string' ? { error: r.error } : { start: r.start, end: r.end, text: r.text };
}

/** The problems the core finds, with the lines the editor jumps to and the files it offers to link. */
export function apiProblems(core: ApiCore, path: string, text: string, linked: readonly string[]): Problem[] {
  if (!text.trim()) return [];
  return coreProblems(core.api_problems(path, text, JSON.stringify(linked.map((p) => ({ path: p })))));
}

/** The endpoint preview of the unsaved text of `own`, among the feature's artifacts, or why there is none. */
export function readApiPreview(core: ApiCore, own: DocRow, text: string, docs: readonly DocRow[]): ApiPreview | { error: string } {
  if (!text.trim()) return { error: 'The text is empty, so there is nothing to preview.' };
  const body = { own: own.a, repo: own.repo, docs: docs.map((d) => ({ a: d.a, repo: d.repo, path: d.path })) };
  const r = JSON.parse(core.api_preview(own.path, text, JSON.stringify(body))) as ApiPreview & { error?: string };
  return typeof r.error === 'string' ? { error: READ_ERRORS[r.error] ?? 'The preview cannot read this text.' } : r;
}

/** One line for each rel the text derives, as the feature's page words it. */
export function relLines(page: DocsPage, p: ApiPreview): string[] {
  return p.rels.map((r) => `${docName(page, r.from)} ${REL_LABEL[r.rel]} ${docName(page, r.to)}`);
}

/** The method and path of an endpoint key, `GET /orders`. */
export function splitKey(key: string): { method: string; path: string } {
  const at = key.indexOf(' ');
  return at < 0 ? { method: key, path: '' } : { method: key.slice(0, at), path: key.slice(at + 1) };
}

/** What a schema can be: a type written inline, a schema of this file, or a linked model, written relative to `own`. */
export function schemaChoices(own: DocRow, form: ApiForm, docs: readonly DocRow[]): { value: string; label: string }[] {
  const types = SCHEMA_TYPES.map((t) => ({ value: `type:${t}`, label: `${t}, written here` }));
  const local = form.schemas.map((n) => ({ value: `ref:#/components/schemas/${n.replace(/~/g, '~0').replace(/\//g, '~1')}`, label: `${n}, in this file` }));
  const files = docs
    .filter((d) => d.kind === 'model' && d.repo === own.repo && d.path !== own.path)
    .map((d) => relativePath(own.path, d.path))
    .sort()
    .map((p) => ({ value: `ref:${p}`, label: `${p}, a linked model` }));
  return [...types, ...local, ...files];
}

/** The value a schema's control holds: its reference, or its type, or '' for none. */
export function schemaValue(s: Schema | undefined): string {
  if (!s) return '';
  if (s.ref) return `ref:${s.ref}`;
  return s.type && !s.type_lock ? `type:${s.type}` : '';
}

/**
 * The change for a schema's control. A new type of a schema written here sets only its type, so its format and the
 * rest stay; a reference, or a type in place of a reference, swaps the schema. Undefined when nothing changes.
 */
export function schemaEdit(s: Schema | undefined, pointer: string, value: string): ApiEdit | undefined {
  if (value === schemaValue(s)) return undefined;
  if (!value) return { op: 'schema', pointer };
  if (value.startsWith('ref:')) return { op: 'schema', pointer, ref: value.slice(4) };
  const type = value.slice(5);
  return s && !s.ref ? { op: 'set', pointer: `${pointer}/type`, value: type } : { op: 'schema', pointer, type };
}

/** The words for a schema in the preview and beside its control. */
export function schemaWords(s: Schema | undefined): string {
  if (!s) return 'no schema';
  if (s.ref) return s.ref;
  if (s.type === 'array') return s.items_ref ? `list of ${s.items_ref}` : s.items_type ? `list of ${s.items_type}` : 'list';
  if (s.fields.length) return `${s.type ?? 'object'} with ${s.fields.join(', ')}`;
  return s.type ?? 'any value';
}

/**
 * The change for a text keyword (summary, operationId, description, name): set, or taken out when the box is emptied.
 * Undefined when nothing changes.
 */
export function textEdit(pointer: string, now: string | undefined, value: string, trim = true): ApiEdit | undefined {
  const v = trim ? value.trim() : value;
  if ((now ?? '') === v) return undefined;
  return v ? { op: 'set', pointer, value: v } : { op: 'remove', pointer };
}

/** The change for a required box: `required: true`, or the key taken out. */
export const requiredEdit = (pointer: string, on: boolean): ApiEdit => (on ? { op: 'set', pointer: `${pointer}/required`, value: true } : { op: 'remove', pointer: `${pointer}/required` });

/** Why a path cannot be used, or '' when it can. The core checks again. */
export function pathProblem(path: string, taken: readonly string[]): string {
  if (!path.startsWith('/')) return 'A path starts with /, as in /orders/{id}.';
  if (/\s/.test(path)) return 'A path has no spaces.';
  if (taken.includes(path)) return `There is already a path ${path}.`;
  return '';
}

/** Why a status cannot be used, or '' when it can: a code from 100 to 599, a range such as 2XX, or default. */
export function statusProblem(status: string, taken: readonly string[]): string {
  if (!/^(default|[1-5](\d\d|XX))$/.test(status)) return 'A status is a code such as 200, a range such as 2XX, or default.';
  if (taken.includes(status)) return `There is already a ${status} response.`;
  return '';
}

/** Why a media type cannot be used, or '' when it can. */
export function mediaProblem(media: string, taken: readonly string[]): string {
  if (!/^[^\s/]+\/[^\s/]+$/.test(media)) return 'A media type is written like application/json.';
  if (taken.includes(media)) return `There is already a ${media} body here.`;
  return '';
}

/** Why a parameter name cannot be used where it goes, or '' when it can. */
export function paramProblem(name: string, where: string, params: readonly Param[]): string {
  if (!name.trim()) return 'Give the parameter a name.';
  if (name !== name.trim()) return 'A name cannot start or end with a space.';
  if (params.some((p) => p.name === name && p.in === where)) return `There is already a parameter ${name} in the ${where}.`;
  return '';
}

/** The kind an unlinked file most likely is when the page links it: what its path says, else a model, since a `$ref` here names a schema. */
export function linkKind(path: string, guess: (p: string) => DocRow['kind']): DocRow['kind'] {
  const k = guess(path);
  return k === 'api' || k === 'model' ? k : 'model';
}
