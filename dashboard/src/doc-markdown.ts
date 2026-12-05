// Markdown from a repo file, as a list of typed nodes. The page builds elements from these with createElement and text
// nodes, so there is no HTML string to sanitize and raw HTML in a file is shown as the text it is
// (docs/design/spec-editor.md#rendering-libraries). No DOM here. Every loop is linear in the input or capped.

export type Inline =
  | { t: 'text'; s: string }
  | { t: 'code'; s: string }
  | { t: 'em'; c: Inline[] }
  | { t: 'strong'; c: Inline[] }
  | { t: 'link'; href: Href; c: Inline[] }
  /** An image is never fetched: its alt text shows, and its address as a link when it is a safe one. */
  | { t: 'image'; alt: string; href: Href | null };

export type Block =
  | { t: 'heading'; level: number; c: Inline[] }
  | { t: 'para'; c: Inline[] }
  | { t: 'code'; s: string; lang: string }
  | { t: 'quote'; c: Block[] }
  | { t: 'list'; ordered: boolean; items: Block[][] }
  | { t: 'rule' };

/** Where a link may go: out to a web page or a mailbox, or to a file in the repo, which is shown and not followed. */
export type Href = { kind: 'web'; href: string; host: string } | { kind: 'mail'; href: string } | { kind: 'path'; path: string };

export interface Parsed {
  blocks: Block[];
  /** True when the node cap cut the document short. */
  truncated: boolean;
}

export const MD_LIMITS = { nodes: 20_000, depth: 6, window: 1000, href: 2048 } as const;

/** Bidi controls, zero-width characters and the like: they change what a reviewer sees without being seen. */
export const HIDDEN = /[\u00ad\u061c\u180e\u200b-\u200f\u202a-\u202e\u2060-\u2064\u2066-\u206f\ufeff\ufff9-\ufffb]/gu;

const HIDDEN_ONE = new RegExp(HIDDEN.source, 'u');

/** The text with each hidden character shown as its code point, so it cannot change what a person reads. */
export function visible(s: string): string {
  return s.replace(HIDDEN, (c) => `\u2039U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}\u203a`);
}

/** The link's kind, or null for one that is refused. Only http, https and mailto leave the page. */
export function safeHref(raw: string): Href | null {
  const u = raw.trim();
  if (!u || u.length > MD_LIMITS.href || /[\u0000-\u0020\u007f-\u009f\\]/u.test(u) || HIDDEN_ONE.test(u)) return null;
  const scheme = /^([a-zA-Z][a-zA-Z0-9+.-]*):/.exec(u);
  if (scheme) {
    const s = scheme[1]!.toLowerCase();
    if (s === 'mailto') return { kind: 'mail', href: u };
    if (s !== 'http' && s !== 'https') return null;
    try {
      const url = new URL(u);
      // A name before an @ makes a link read as one host and go to another.
      if (url.username || url.password || !url.hostname) return null;
      return { kind: 'web', href: url.href, host: url.host };
    } catch {
      return null;
    }
  }
  // Protocol-relative and anything that is not a plain repo path.
  if (u.startsWith('//') || u.startsWith('#')) return null;
  return { kind: 'path', path: u };
}

interface Budget {
  n: number;
  truncated: boolean;
}

const take = (b: Budget): boolean => {
  if (b.n >= MD_LIMITS.nodes) return (b.truncated = true), false;
  b.n++;
  return true;
};

const ESCAPABLE = '\\`*_{}[]()#+-.!<>|~"\'&';

/** Inline spans of one run of text. */
function inline(src: string, b: Budget, depth: number): Inline[] {
  const out: Inline[] = [];
  let text = '';
  const flush = () => {
    if (text && take(b)) out.push({ t: 'text', s: text });
    text = '';
  };
  const push = (n: Inline) => {
    flush();
    if (take(b)) out.push(n);
  };
  let i = 0;
  while (i < src.length) {
    const ch = src[i]!;
    if (ch === '\\' && i + 1 < src.length && ESCAPABLE.includes(src[i + 1]!)) {
      text += src[i + 1];
      i += 2;
      continue;
    }
    if (ch === '`') {
      let n = 1;
      while (src[i + n] === '`') n++;
      const fence = '`'.repeat(n);
      const end = src.indexOf(fence, i + n);
      if (end > 0 && end - i <= MD_LIMITS.window && src[end + n] !== '`') {
        push({ t: 'code', s: src.slice(i + n, end).replace(/^ (.*) $/s, '$1') });
        i = end + n;
        continue;
      }
      text += fence;
      i += n;
      continue;
    }
    const image = ch === '!' && src[i + 1] === '[';
    if ((ch === '[' || image) && depth < MD_LIMITS.depth) {
      const open = i + (image ? 1 : 0);
      const close = src.indexOf('](', open);
      if (close > 0 && close - open <= MD_LIMITS.window && !src.slice(open + 1, close).includes('\n\n')) {
        const end = src.indexOf(')', close + 2);
        if (end > 0 && end - close <= MD_LIMITS.href + 64) {
          // A title after the address is dropped; the address is what the reader needs to judge.
          const target = src.slice(close + 2, end).trim().split(/\s+/)[0] ?? '';
          const label = src.slice(open + 1, close);
          const href = safeHref(target.replace(/^<(.*)>$/, '$1'));
          if (image) push({ t: 'image', alt: visible(label), href });
          else if (href) push({ t: 'link', href, c: noLinks(inline(label, b, depth + 1)) });
          else {
            flush();
            out.push(...inline(label, b, depth + 1));
            text += ` (link to ${visible(target.slice(0, 80))} not followed)`;
          }
          i = end + 1;
          continue;
        }
      }
    }
    if (ch === '<') {
      const auto = /^<((?:https?:\/\/|mailto:)[^\s<>]{1,2000})>/i.exec(src.slice(i, i + 2100));
      const href = auto ? safeHref(auto[1]!) : null;
      if (auto && href) {
        push({ t: 'link', href, c: [{ t: 'text', s: auto[1]! }] });
        i += auto[0].length;
        continue;
      }
    }
    if ((ch === '*' || ch === '_') && depth < MD_LIMITS.depth) {
      const strong = src[i + 1] === ch;
      const mark = strong ? ch + ch : ch;
      const from = i + mark.length;
      const end = src.indexOf(mark, from);
      const inner = end > from ? src.slice(from, end) : '';
      // Not emphasis when it opens before a space or is too far from its end, so "2 * 3 * 4" stays text.
      if (end > from && end - from <= MD_LIMITS.window && !/^\s/.test(inner) && !/\s$/.test(inner) && (ch === '*' || !/\w/.test(src[i - 1] ?? ' '))) {
        push(strong ? { t: 'strong', c: inline(inner, b, depth + 1) } : { t: 'em', c: inline(inner, b, depth + 1) });
        i = end + mark.length;
        continue;
      }
      text += mark;
      i += mark.length;
      continue;
    }
    text += ch;
    i++;
  }
  flush();
  // Hidden characters are made visible once, in the leaves.
  return out.map((n) => (n.t === 'text' || n.t === 'code' ? { ...n, s: visible(n.s) } : n));
}

const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const FENCE = /^ {0,3}(`{3,}|~{3,})[ \t]*([^`\s]*)[^`]*$/;
const ITEM = /^ {0,3}([-*+]|\d{1,9}[.)])[ \t]+(.*)$/;

function blocks(lines: string[], b: Budget, depth: number): Block[] {
  const out: Block[] = [];
  const add = (x: Block) => void (take(b) && out.push(x));
  let i = 0;
  while (i < lines.length && !b.truncated) {
    const line = lines[i]!;
    if (!line.trim()) {
      i++;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const mark = fence[1]!;
      const body: string[] = [];
      i++;
      while (i < lines.length && !(lines[i]!.trimStart().startsWith(mark[0]!.repeat(mark.length)) && /^[`~]+\s*$/.test(lines[i]!.trim()))) body.push(lines[i++]!);
      i++;
      add({ t: 'code', s: visible(body.join('\n')), lang: visible(fence[2] ?? '').slice(0, 30) });
      continue;
    }
    const head = HEADING.exec(line);
    if (head) {
      add({ t: 'heading', level: head[1]!.length, c: inline((head[2] ?? '').trim(), b, 0) });
      i++;
      continue;
    }
    if (RULE.test(line)) {
      add({ t: 'rule' });
      i++;
      continue;
    }
    if (/^( {4}|\t)/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && (/^( {4}|\t)/.test(lines[i]!) || !lines[i]!.trim())) body.push(lines[i++]!.replace(/^( {4}|\t)/, ''));
      add({ t: 'code', s: visible(body.join('\n').replace(/\n+$/, '')), lang: '' });
      continue;
    }
    if (line.trimStart().startsWith('>') && depth < MD_LIMITS.depth) {
      const body: string[] = [];
      while (i < lines.length && lines[i]!.trim() && lines[i]!.trimStart().startsWith('>')) body.push(lines[i++]!.trimStart().replace(/^> ?/, ''));
      add({ t: 'quote', c: blocks(body, b, depth + 1) });
      continue;
    }
    const item = ITEM.exec(line);
    if (item && depth < MD_LIMITS.depth) {
      const ordered = /\d/.test(item[1]!);
      const items: Block[][] = [];
      while (i < lines.length && !b.truncated) {
        const m = ITEM.exec(lines[i]!);
        if (!m || /\d/.test(m[1]!) !== ordered) break;
        const body = [m[2]!];
        i++;
        // Lines indented under the marker, and one blank line between them, belong to the item.
        while (i < lines.length && (/^( {2,}|\t)\S/.test(lines[i]!) || (!lines[i]!.trim() && /^( {2,}|\t)\S/.test(lines[i + 1] ?? '')))) body.push(lines[i++]!.replace(/^( {2,4}|\t)/, ''));
        if (take(b)) items.push(blocks(body, b, depth + 1));
      }
      add({ t: 'list', ordered, items });
      continue;
    }
    const para: string[] = [];
    while (i < lines.length && lines[i]!.trim() && !(para.length && (HEADING.test(lines[i]!) || FENCE.test(lines[i]!) || RULE.test(lines[i]!) || lines[i]!.trimStart().startsWith('>') || ITEM.test(lines[i]!)))) para.push(lines[i++]!.trim());
    add({ t: 'para', c: inline(para.join(' '), b, 0) });
  }
  return out;
}

/** Front matter is not shown: a leading `---` block that closes within its first 100 lines. */
function withoutFrontMatter(lines: string[]): string[] {
  if (lines[0]?.trimEnd() !== '---') return lines;
  const end = lines.slice(1, 101).findIndex((l) => l.trimEnd() === '---' || l.trimEnd() === '...');
  return end < 0 ? lines : lines.slice(end + 2);
}

/** Parses a Markdown file. Never throws, and stops adding nodes at the cap. */
export function parseMarkdown(text: string): Parsed {
  const b: Budget = { n: 0, truncated: false };
  const lines = withoutFrontMatter(text.replace(/\r\n?/g, '\n').split('\n'));
  return { blocks: blocks(lines, b, 0), truncated: b.truncated };
}

/** A link inside a link label would nest anchors, so the inner one keeps only its text. */
function noLinks(nodes: Inline[]): Inline[] {
  return nodes.flatMap((n): Inline[] => (n.t === 'link' ? noLinks(n.c) : n.t === 'em' || n.t === 'strong' ? [{ ...n, c: noLinks(n.c) }] : [n]));
}
