// Draws a parsed Markdown file with createElement and text nodes (src/doc-markdown.ts). Nothing here reads a string as
// markup, so a file cannot add a script, a style, an image that loads, or a link that goes anywhere but a web page or a
// mailbox. A link shows where it goes, and a repo path is shown and not followed.
import { parseMarkdown, type Block, type Href, type Inline } from '../doc-markdown.ts';
import { h } from './dom.ts';

function anchor(href: Extract<Href, { kind: 'web' | 'mail' }>, children: (Node | string)[]): HTMLElement {
  const a = h('a', { href: href.href, rel: 'noopener noreferrer', target: '_blank', class: 'md-link' }, ...children);
  return h('span', {}, a, ' ', h('span', { class: 'muted small' }, href.kind === 'web' ? `(${href.host})` : '(email)'));
}

function inlineNodes(list: readonly Inline[]): (Node | string)[] {
  return list.map((n): Node | string => {
    if (n.t === 'text') return n.s;
    if (n.t === 'code') return h('code', {}, n.s);
    if (n.t === 'em') return h('em', {}, ...inlineNodes(n.c));
    if (n.t === 'strong') return h('strong', {}, ...inlineNodes(n.c));
    if (n.t === 'link') {
      const kids = inlineNodes(n.c);
      return n.href.kind === 'path' ? h('span', {}, ...kids, ' ', h('code', { class: 'small' }, `(${n.href.path})`)) : anchor(n.href, kids);
    }
    const label = `Image: ${n.alt || 'no description'}`;
    if (!n.href) return h('span', { class: 'md-image' }, label);
    return n.href.kind === 'path' ? h('span', { class: 'md-image' }, label, ' ', h('code', { class: 'small' }, `(${n.href.path})`)) : anchor(n.href, [label]);
  });
}

function blockNodes(list: readonly Block[], level: number): Node[] {
  return list.map((b): Node => {
    if (b.t === 'heading') return h(`h${Math.min(6, level + b.level)}` as 'h4', { class: 'md-heading' }, ...inlineNodes(b.c));
    if (b.t === 'para') return h('p', {}, ...inlineNodes(b.c));
    if (b.t === 'code') return h('pre', { class: 'md-code', tabindex: '0', 'aria-label': b.lang ? `Code, ${b.lang}` : 'Code' }, h('code', {}, b.s));
    if (b.t === 'quote') return h('blockquote', {}, ...blockNodes(b.c, level));
    if (b.t === 'rule') return h('hr', {});
    return h(b.ordered ? 'ol' : 'ul', {}, ...b.items.map((it) => h('li', {}, ...blockNodes(it, level))));
  });
}

/** The preview of a Markdown file. The page's own headings come first, so the file's `#` starts under the editor's h3. */
export function renderMarkdown(text: string): HTMLElement {
  const parsed = parseMarkdown(text);
  return h('div', { class: 'md' },
    ...(parsed.blocks.length ? blockNodes(parsed.blocks, 3) : [h('p', { class: 'muted' }, 'Nothing to preview yet.')]),
    parsed.truncated ? h('p', { class: 'muted small', role: 'status' }, 'The preview stops here: the file has more elements than it draws.') : null);
}
