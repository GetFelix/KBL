// A feature's code on the page (docs/design/spec-editor.md#call-graph): which code symbols its items change, each
// repo's call graph in force, the items that link one symbol in common, and the slice of the call graph around the
// links. No DOM. The call graph is CI's, ingest reads it and kbl-core derives the edges; the page places the slice
// with the core's `slice_view` (through the wasm build) and computes nothing about calls itself.
import { plainDeep } from './plain-text.ts';
import type { Control } from './features.ts';
import type { Request } from './writes.ts';

/** The caps the fold and the routes enforce (core/src/work.rs, core/src/callgraph.rs). */
export const CODE_LIMITS = { symbol: 256, query: 256, results: 50, perItem: 50, perFeature: 1000 } as const;

/** Why ingest could not read a repo's call graph, by the code it wrote. */
export const INDEX_ERROR: Record<string, string> = {
  not_found: 'CI has written no call graph for this commit yet',
  too_large: 'the call graph is over 16 MiB',
  not_text: 'the call graph is not a text file',
  bad_syntax: 'the call graph does not parse',
  bad_format: 'the file is not a kbl-callgraph/1 file',
  wrong_commit: 'the file names another commit',
  too_many_nodes: 'the call graph has more than 500,000 symbols',
  too_many_edges: 'the call graph has more than 2,000,000 calls',
  symbol_too_long: 'a symbol in the call graph is over 256 bytes',
  bad_node: 'a symbol in the call graph is empty or holds a control character',
  duplicate_node: 'the call graph names one symbol twice',
  duplicate_edge: 'the call graph names one call twice',
  dangling_edge: 'the call graph has a call to a symbol it does not hold',
};

export interface CodeRepo {
  repo: string;
  index: { commit: string; digest: string; symbols: number; edges: number; at: number } | null;
  error: { code: string; commit: string; at: number } | null;
  analysis: { at: number; edges: number; overlaps: number; slice: string } | null;
  analysed: boolean;
}
export interface CodeLinkRow { item: string; title: string | null; repo: string; symbol: string; by: string; proposal: number | null }
export interface CodeOverlapRow { a: string; b: string; symbol: string }
export interface CodePage { repos: CodeRepo[]; links: CodeLinkRow[]; overlaps: CodeOverlapRow[]; version: number }

const list = (x: unknown): unknown[] => (Array.isArray(x) ? x : []);
const str = (x: unknown): x is string => typeof x === 'string';
const num = (x: unknown): x is number => typeof x === 'number' && Number.isFinite(x);
const COMMIT = /^[0-9a-f]{40}$/;

/** Reads the `code` part of the tracker's docs answer. A tracker older than the call graph sends none: an empty page. */
export function parseCode(x: unknown): CodePage {
  const c = (x ?? {}) as Record<string, unknown>;
  const repos = list(c.repos).flatMap((r): CodeRepo[] => {
    const v = r as Record<string, unknown> | null;
    if (!v || !str(v.repo)) return [];
    const i = v.index as Record<string, unknown> | null | undefined;
    const e = v.error as Record<string, unknown> | null | undefined;
    const a = v.analysis as Record<string, unknown> | null | undefined;
    return [{
      repo: v.repo,
      index: i && str(i.commit) && COMMIT.test(i.commit) && str(i.digest) && num(i.symbols) && num(i.edges) ? { commit: i.commit, digest: i.digest, symbols: i.symbols, edges: i.edges, at: num(i.at) ? i.at : 0 } : null,
      error: e && str(e.code) && str(e.commit) ? { code: e.code, commit: e.commit, at: num(e.at) ? e.at : 0 } : null,
      analysis: a && str(a.slice) && num(a.edges) && num(a.overlaps) ? { at: num(a.at) ? a.at : 0, edges: a.edges, overlaps: a.overlaps, slice: a.slice } : null,
      analysed: v.analysed === true,
    }];
  });
  const links = list(c.links).flatMap((l): CodeLinkRow[] => {
    const v = l as Record<string, unknown> | null;
    if (!v || !str(v.item) || !str(v.repo) || !str(v.symbol)) return [];
    return [{ item: v.item, title: str(v.title) ? v.title : null, repo: v.repo, symbol: v.symbol, by: str(v.by) ? v.by : '', proposal: num(v.proposal) ? v.proposal : null }];
  });
  const overlaps = list(c.overlaps).flatMap((o): CodeOverlapRow[] => {
    const v = o as Record<string, unknown> | null;
    return v && str(v.a) && str(v.b) && str(v.symbol) ? [{ a: v.a, b: v.b, symbol: v.symbol }] : [];
  });
  return plainDeep({ repos, links, overlaps, version: num(c.version) ? c.version : 0 });
}

/** The short name of a SCIP symbol, as the core's `symbol_label`: its last part, without the closing `.`. */
export function symbolLabel(symbol: string): string {
  const last = symbol.slice(symbol.lastIndexOf(' ') + 1);
  const short = last.endsWith('.') ? last.slice(0, -1) : last;
  return short || symbol;
}

/** What the page says of a repo's call graph: the commit in force, how old the read is, or why the last read failed. */
export function indexText(r: CodeRepo): string {
  const short = (c: string) => c.slice(0, 7);
  const failed = r.error ? `The last read at ${short(r.error.commit)} failed: ${INDEX_ERROR[r.error.code] ?? r.error.code}.` : '';
  if (!r.index) return failed || 'No call graph read yet. CI writes one for each commit on the default branch to the kbl-index branch.';
  const read = `Call graph of ${short(r.index.commit)}: ${r.index.symbols.toLocaleString('en')} symbols, ${r.index.edges.toLocaleString('en')} calls.`;
  return failed ? `${read} ${failed} The older graph stays in force.` : read;
}

/** Whether the derived code edges are current: none to make, made for these links and this graph, or not yet. */
export function analysisText(r: CodeRepo, links: number): string {
  if (!links) return 'No item links code in this repo.';
  if (!r.index) return 'Code edges wait for a call graph.';
  if (!r.analysed || !r.analysis) return 'Ingest has not yet worked out the code edges for the latest links.';
  const e = r.analysis.edges;
  const o = r.analysis.overlaps;
  return `${e} ${e === 1 ? 'code edge' : 'code edges'} and ${o} ${o === 1 ? 'overlap' : 'overlaps'} from the latest links.`;
}

/** Why a symbol cannot be linked as typed, or ''. The fold checks again. */
export function symbolProblem(symbol: string): string {
  const s = symbol.trim();
  if (!s) return 'Enter a symbol, or search for one.';
  if (new TextEncoder().encode(s).length > CODE_LIMITS.symbol) return `A symbol is at most ${CODE_LIMITS.symbol} bytes.`;
  if (/[\u0000-\u001f\u007f]/.test(s)) return 'A symbol has no control characters.';
  return '';
}

/** Why a search cannot be sent as typed, or ''. */
export function queryProblem(query: string): string {
  if (/[\u0000-\u001f\u007f]/.test(query)) return 'A search has no control characters.';
  if (new TextEncoder().encode(query).length > CODE_LIMITS.query) return `A search is at most ${CODE_LIMITS.query} bytes.`;
  return '';
}

const CODE = '/v1/work/features/code';
export const codeLinkRequest = (feature: string, a: { item: string; repo: string; symbol: string }): Request =>
  ({ path: `${CODE}/link`, body: { feature, item: a.item, repo: a.repo, symbol: a.symbol.trim() } });
export const codeUnlinkRequest = (feature: string, a: { item: string; repo: string; symbol: string }): Request =>
  ({ path: `${CODE}/unlink`, body: { feature, item: a.item, repo: a.repo, symbol: a.symbol } });
export const codeSymbolsRequest = (feature: string, repo: string, query: string): Request =>
  ({ path: `${CODE}/symbols`, body: { feature, repo, query } });
export const codeSliceRequest = (feature: string, repo: string): Request => ({ path: `${CODE}/slice`, body: { feature, repo } });

export interface SymbolHit { symbol: string; file: string; line: number }
/** A search answer: the graph searched, or null when the repo has none yet, and at most 50 symbols. */
export function parseSymbols(x: unknown): { index: { commit: string } | null; symbols: SymbolHit[] } {
  const b = (x ?? {}) as Record<string, unknown>;
  const i = b.index as Record<string, unknown> | null | undefined;
  const symbols = list(b.symbols).flatMap((s): SymbolHit[] => {
    const v = s as Record<string, unknown> | null;
    return v && str(v.symbol) && str(v.file) && num(v.line) ? [{ symbol: v.symbol, file: v.file, line: v.line }] : [];
  }).slice(0, CODE_LIMITS.results);
  return plainDeep({ index: i && str(i.commit) ? { commit: i.commit } : null, symbols });
}

export interface SliceNodeView { symbol: string; label: string; file: string; line: number; items: string[]; col: number; row: number }
export interface CallPathView { item: string; on: string; path: string[] }
export interface SliceView {
  repo: string;
  commit: string;
  nodes: SliceNodeView[];
  edges: [number, number][];
  columns: number;
  rows: number;
  paths: CallPathView[];
  not_in_index: { item: string; symbol: string }[];
  left_out: { nodes: number; edges: number; pairs: number; overlaps: number; not_in_index: number };
}

/** The core's `slice_view` answer, or null for a slice the core refused or a shape this build does not read. */
export function parseSliceView(text: string): SliceView | null {
  let v: Record<string, unknown>;
  try {
    v = JSON.parse(text) as Record<string, unknown>;
  } catch {
    return null;
  }
  if (!v || 'error' in v || !Array.isArray(v.nodes) || !Array.isArray(v.edges)) return null;
  const nodes = v.nodes as SliceNodeView[];
  const ok = nodes.every((n) => str(n?.symbol) && str(n.label) && num(n.col) && num(n.row) && Array.isArray(n.items))
    && (v.edges as unknown[]).every((e) => Array.isArray(e) && e.length === 2 && e.every((i) => num(i) && i < nodes.length));
  return ok ? plainDeep(v as unknown as SliceView) : null;
}

/** Each derived edge's reason as a line: who waits for whom, through which calls. */
export function pathLines(v: SliceView): string[] {
  return v.paths.map((p) => `${p.item} waits for ${p.on}: ${p.path.map(symbolLabel).join(' calls ')}.`);
}

/** Each call in the slice as a line, for anyone who does not see the drawing. */
export function callLines(v: SliceView): string[] {
  return v.edges.map(([a, b]) => `${v.nodes[a]!.label} calls ${v.nodes[b]!.label}.`);
}

/** What the slice left out over its caps, in words, or ''. */
export function leftOutText(v: SliceView): string {
  const parts: string[] = [];
  const l = v.left_out;
  if (l.nodes) parts.push(`${l.nodes} more ${l.nodes === 1 ? 'symbol' : 'symbols'}`);
  if (l.edges) parts.push(`${l.edges} more ${l.edges === 1 ? 'call' : 'calls'}`);
  if (l.pairs) parts.push(`${l.pairs} more ${l.pairs === 1 ? 'code edge' : 'code edges'}`);
  if (l.overlaps) parts.push(`${l.overlaps} more ${l.overlaps === 1 ? 'overlap' : 'overlaps'}`);
  if (!parts.length) return '';
  return `Left out to keep it bounded: ${parts.join(', ')}. If the feature links too many symbols, narrow them to the ones its items change.`;
}

/** Whether linking and searching code are open to this person, with the sentence that says why not. */
export function codeControls(c: { signedIn: boolean; checking: boolean; closed: boolean; codeLink: boolean; codeSearch: boolean; known: boolean }): { link: Control; search: Control } {
  const no = (reason: string) => ({ enabled: false, reason });
  if (!c.signedIn) return { link: no('Sign in to act.'), search: no('Sign in to act.') };
  if (!c.known) return { link: no(c.checking ? 'Checking what you may do.' : 'The tracker did not say what you may do. Reload the page.'), search: no('Checking what you may do.') };
  const search = c.codeSearch ? { enabled: true, reason: '' } : no('Only a viewer and above can search the code.');
  if (c.closed) return { link: no('This feature is closed.'), search };
  return { link: c.codeLink ? { enabled: true, reason: '' } : no('Only a triager or above can link items to code.'), search };
}
