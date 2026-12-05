import assert from 'node:assert/strict';
import { test } from 'node:test';
import { MD_LIMITS, parseMarkdown, safeHref, visible, type Block, type Inline } from '../src/doc-markdown.ts';

const first = (md: string): Block => parseMarkdown(md).blocks[0]!;
const inlines = (md: string): Inline[] => (first(md) as Extract<Block, { t: 'para' }>).c;

test('only web, mail and repo paths are links, and everything else is refused', () => {
  for (const bad of ['javascript:alert(1)', 'JaVaScRiPt:alert(1)', 'data:text/html,x', 'vbscript:x', 'file:///etc/passwd', '//evil.example/x', 'java\nscript:x', 'http://a@evil.example/', 'https://good.example\\@evil.example', '#top', '']) assert.equal(safeHref(bad), null, bad);
  assert.deepEqual(safeHref('https://example.com/a?b=1'), { kind: 'web', href: 'https://example.com/a?b=1', host: 'example.com' });
  assert.equal(safeHref('mailto:a@b.example')?.kind, 'mail');
  assert.deepEqual(safeHref('docs/other.md'), { kind: 'path', path: 'docs/other.md' });
});

test('a script link in a file becomes text with its address named, never a link', () => {
  const n = inlines('[click](javascript:alert(1))');
  assert.ok(n.every((x) => x.t !== 'link'));
  assert.match(JSON.stringify(n), /not followed/);
});

test('raw html is text and never an element node', () => {
  const b = parseMarkdown('<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>').blocks;
  assert.equal(b.length, 2);
  for (const x of b) assert.equal(x.t, 'para');
  assert.match(JSON.stringify(b), /<script>alert\(1\)<\/script>/);
});

test('an image is never a node that loads: its alt text and a checked address are all there is', () => {
  const n = inlines('![logo](https://t.example/p.png)')[0]!;
  assert.equal(n.t, 'image');
  assert.equal((n as Extract<Inline, { t: 'image' }>).alt, 'logo');
  assert.equal((inlines('![x](javascript:alert(1))')[0] as Extract<Inline, { t: 'image' }>).href, null);
});

test('hidden characters are shown as code points', () => {
  assert.equal(visible('a‮b'), 'a‹U+202E›b');
  assert.match(JSON.stringify(parseMarkdown('safe ‮txt.exe')), /U\+202E/);
});

test('front matter is ignored, and headings, lists, code and quotes parse', () => {
  const p = parseMarkdown('---\ntitle: x\n---\n# Title\n\n- one\n- two\n\n```js\nlet a = 1;\n```\n\n> quoted *em* and **strong** and `code`\n');
  assert.deepEqual(p.blocks.map((b) => b.t), ['heading', 'list', 'code', 'quote']);
  assert.equal((p.blocks[1] as Extract<Block, { t: 'list' }>).items.length, 2);
  assert.equal((p.blocks[2] as Extract<Block, { t: 'code' }>).lang, 'js');
});

test('a file with more nodes than the cap is cut and says so', () => {
  const p = parseMarkdown('word\n\n'.repeat(MD_LIMITS.nodes + 50));
  assert.equal(p.truncated, true);
  assert.ok(p.blocks.length <= MD_LIMITS.nodes);
});

test('hostile nesting and long runs of markers finish quickly', () => {
  const t0 = performance.now();
  parseMarkdown('['.repeat(200_000));
  parseMarkdown('*a'.repeat(100_000));
  parseMarkdown('> '.repeat(5_000) + 'x');
  parseMarkdown('- '.repeat(5_000) + 'x');
  parseMarkdown('`'.repeat(100_000));
  assert.ok(performance.now() - t0 < 5000);
});

test('a link inside a link label does not nest anchors', () => {
  const n = inlines('[a [b](https://in.example) c](https://out.example)');
  const outer = n[0] as Extract<Inline, { t: 'link' }>;
  assert.equal(outer.t, 'link');
  assert.ok(!JSON.stringify(outer.c).includes('"link"'));
});
