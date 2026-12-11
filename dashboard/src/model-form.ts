// The model form (docs/design/spec-editor.md#forms-for-models): what the page shows of a JSON Schema model and the
// changes it asks for. The schema is read and changed by the core crate, through wasm, so the form and the text cannot
// disagree: every change is a small replacement of the text, applied to the one text box, so undo covers form and text.
// This file holds only what is pure, so it is tested in node with the wasm built for node.
import type { DocRow } from './feature-docs.ts';
import type { Problem } from './doc-editor.ts';

/** The core's model functions, as wasm exports them: each takes and returns JSON text. */
export interface ModelCore {
  model_form(path: string, text: string): string;
  model_problems(path: string, text: string, linked: string): string;
  model_edit(path: string, text: string, edit: string): string;
  model_graph(path: string, text: string): string;
}

export interface Field {
  name: string;
  pointer: string;
  /** Why the form leaves this field to Text mode, when it does. */
  lock?: string;
  required: boolean;
  type?: string;
  type_lock?: string;
  description?: string;
  format?: string;
  enum?: string[];
  enum_lock?: string;
  ref?: string;
  items_type?: string;
  items_ref?: string;
  /** Keywords the form does not edit, which stay in the text as written. */
  kept: string[];
}

export interface Member { pointer: string; label: string; ref?: string }
export interface Combo { keyword: string; pointer: string; members: Member[] }

export interface SchemaForm {
  name: string;
  pointer: string;
  lock?: string;
  type?: string;
  title?: string;
  description?: string;
  fields: Field[];
  combos: Combo[];
  kept: string[];
}

export interface Form { syntax: 'json' | 'yaml'; defs_table: string; schemas: SchemaForm[] }

/** One change, in the shape the core reads. */
export type Edit =
  | { op: 'set'; pointer: string; value: unknown }
  | { op: 'remove'; pointer: string }
  | { op: 'push'; pointer: string; value: unknown }
  | { op: 'add_field'; schema: string; name: string; type: string }
  | { op: 'remove_field'; schema: string; name: string }
  | { op: 'rename_field'; schema: string; from: string; to: string }
  | { op: 'required'; schema: string; name: string; on: boolean }
  | { op: 'add_def'; name: string; type: string };

/** A replacement of the text, in UTF-16 code units as a textarea counts them. */
export interface TextEdit { start: number; end: number; text: string }

export interface GraphNode { label: string; external: boolean; col: number; row: number }
export interface RefGraph { nodes: GraphNode[]; edges: [number, number][]; columns: number; rows: number; omitted: number }

/** The types a field can have, in the order the menu lists them. */
export const TYPES = ['string', 'integer', 'number', 'boolean', 'object', 'array', 'null'] as const;

const READ_ERRORS: Record<string, string> = {
  bad_syntax: 'The text does not parse, so there is no form. Fix it in Text mode; the problems list says where.',
  too_large: 'The text is too large for the form. Edit it in Text mode.',
  too_deep: 'The schema nests too deeply for the form. Edit it in Text mode.',
  not_text: 'The text is not plain text, so there is no form.',
  unsupported_version: 'The form reads JSON Schema 2020-12. This file names another version, so edit it in Text mode.',
  not_found: 'There is nothing to show yet.',
};

/** The form for the text, or a sentence saying why there is none. An empty text has none. */
export function readForm(core: ModelCore, path: string, text: string): { form: Form } | { error: string } {
  if (!text.trim()) return { error: 'The text is empty. Open a copy of the file, or type a schema in Text mode, and the form follows it.' };
  const r = JSON.parse(core.model_form(path, text)) as { form?: Form; error?: string };
  return r.form ? { form: r.form } : { error: READ_ERRORS[r.error ?? ''] ?? 'The form cannot read this text. Edit it in Text mode.' };
}

/** The change as text, or the sentence that says why the form refused it. */
export function editText(core: ModelCore, path: string, text: string, edit: Edit): TextEdit | { error: string } {
  const r = JSON.parse(core.model_edit(path, text, JSON.stringify(edit))) as TextEdit & { error?: string };
  return typeof r.error === 'string' ? { error: r.error } : { start: r.start, end: r.end, text: r.text };
}

/** The shortest reference from the file `own` to the repo path `to`, as the core writes it. */
export function relativePath(own: string, to: string): string {
  const from = own.split('/').slice(0, -1);
  const parts = to.split('/');
  let same = 0;
  while (same < from.length && same < parts.length - 1 && from[same] === parts[same]) same++;
  return [...Array<string>(from.length - same).fill('..'), ...parts.slice(same)].join('/');
}

/** The repo paths of the feature's other artifacts in the same repo: what a `$ref` to another file may name. */
export function linkedPaths(own: DocRow, docs: readonly DocRow[]): string[] {
  return docs.filter((d) => d.repo === own.repo && d.path !== own.path).map((d) => d.path).sort();
}

/** What a `$ref` can point at: the file's own definitions, then the linked model files, written relative to `own`. */
export function refChoices(own: DocRow, form: Form, docs: readonly DocRow[]): { value: string; label: string }[] {
  const defs = form.schemas
    .filter((s) => s.pointer !== '')
    .map((s) => ({ value: `#${s.pointer}`, label: `${s.name}, in this file` }));
  const files = docs
    .filter((d) => d.kind === 'model' && d.repo === own.repo && d.path !== own.path)
    .map((d) => relativePath(own.path, d.path))
    .sort()
    .map((p) => ({ value: p, label: `${p}, a linked model` }));
  return [...defs, ...files];
}

/** The problems the core finds, with the lines the editor jumps to. `linked` holds repo paths. */
export function modelProblems(core: ModelCore, path: string, text: string, linked: readonly string[]): Problem[] {
  if (!text.trim()) return [];
  return coreProblems(core.model_problems(path, text, JSON.stringify(linked.map((p) => ({ path: p })))));
}

/** The core's problems answer as the editor's list: a line, the words, and the file to link when there is one. */
export function coreProblems(answer: string): Problem[] {
  const all = JSON.parse(answer) as { line: number; message: string; link?: unknown }[];
  return all.map((p) => (typeof p.link === 'string' ? { line: p.line, message: p.message, link: p.link } : { line: p.line, message: p.message }));
}

/** The reference graph, or null when the text has none to draw. */
export function readGraph(core: ModelCore, path: string, text: string): RefGraph | null {
  if (!text.trim()) return null;
  const r = JSON.parse(core.model_graph(path, text)) as RefGraph & { error?: string };
  return r.error ? null : r;
}

/** One line per reference, the same facts as the drawing. */
export function graphLines(g: RefGraph): string[] {
  return g.edges.map(([from, to]) => `${g.nodes[from].label} refers to ${g.nodes[to].label}${g.nodes[to].external ? ', in another file' : ''}`);
}

/** The words for a field's type in the preview table. */
export function typeWords(f: Field): string {
  if (f.ref) return `see ${f.ref}`;
  if (f.type === 'array') return f.items_ref ? `list of ${f.items_ref}` : f.items_type ? `list of ${f.items_type}` : 'list';
  if (f.enum?.length) return `one of ${f.enum.join(', ')}`;
  return f.type ?? (f.type_lock ? 'several types' : 'any');
}

/** The value an enum box holds, and the list it is read back as: comma separated, blanks dropped, no repeats. */
export const enumText = (values: readonly string[] | undefined): string => (values ?? []).join(', ');
export function enumValues(text: string): string[] {
  return [...new Set(text.split(',').map((s) => s.trim()).filter(Boolean))];
}

/** Why a field name cannot be used, or '' when it can. The core checks again. */
export function nameProblem(name: string, taken: readonly string[]): string {
  if (!name.trim()) return 'Give the field a name.';
  if (name !== name.trim()) return 'A name cannot start or end with a space.';
  if (taken.includes(name)) return `There is already a field named ${name}.`;
  return '';
}

/**
 * The change for a field's control: setting a keyword, or taking it out when the box is emptied.
 * Undefined when nothing changes.
 */
export function keywordEdit(f: Field, keyword: 'description' | 'format' | 'type' | '$ref', value: string): Edit | undefined {
  const now = keyword === '$ref' ? f.ref : keyword === 'type' ? f.type : f[keyword];
  const v = keyword === 'description' ? value : value.trim();
  if ((now ?? '') === v) return undefined;
  const pointer = `${f.pointer}/${keyword === '$ref' ? '$ref' : keyword}`;
  return v ? { op: 'set', pointer, value: v } : { op: 'remove', pointer };
}

/** The change for the enum box. */
export function enumEdit(f: Field, text: string): Edit | undefined {
  const next = enumValues(text);
  if (next.join('\u0000') === (f.enum ?? []).join('\u0000')) return undefined;
  return next.length ? { op: 'set', pointer: `${f.pointer}/enum`, value: next } : { op: 'remove', pointer: `${f.pointer}/enum` };
}

/** The change for the items type of a list field. */
export function itemsEdit(f: Field, type: string): Edit | undefined {
  if ((f.items_type ?? '') === type || f.items_ref) return undefined;
  return type ? { op: 'set', pointer: `${f.pointer}/items/type`, value: type } : { op: 'remove', pointer: `${f.pointer}/items` };
}

/** The text box's problems and the core's, as one list. A file that is not JSON already says so once. */
export function mergeProblems(base: readonly Problem[], model: readonly Problem[], max: number): Problem[] {
  const broken = base.some((p) => p.message.startsWith('This is not valid JSON'));
  return [...base, ...(broken ? [] : model)].slice(0, max);
}
