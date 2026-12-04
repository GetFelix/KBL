// Text that came from upstream, an agent or another person is shown, never trusted. A bidi override reorders
// the characters around it (a title that reads "gnp.exe"), and a control character can hide or move text.

// Embeddings and overrides, isolates, the directional marks, and the Arabic letter mark.
const BIDI = '\\u202A-\\u202E\\u2066-\\u2069\\u200E\\u200F\\u061C';
const SINGLE_LINE = new RegExp(`[${BIDI}\\u0000-\\u001F\\u007F-\\u009F]`, 'g');
const MULTI_LINE = new RegExp(`[${BIDI}\\u0000-\\u0008\\u000B-\\u001F\\u007F-\\u009F]`, 'g');

/** `s` without bidi control characters and C0/C1 controls. A multi-line text keeps its newlines and tabs; a carriage return goes. */
export const plain = (s: string, multiline = false): string => s.replace(multiline ? MULTI_LINE : SINGLE_LINE, '');

/** The same for every string in parsed JSON, whatever field it sits in. Texts may be multi-line, so newline and tab stay. */
export function plainDeep<T>(v: T): T {
  if (typeof v === 'string') return plain(v, true) as T;
  if (Array.isArray(v)) return v.map(plainDeep) as T;
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, plainDeep(x)])) as T;
  return v;
}
