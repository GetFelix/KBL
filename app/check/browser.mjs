// Opens the Dioxus web build (app/) in headless Chrome under the dashboard's own policy, the
// way nginx serves it at /, and visits every view and every doc form of the fixture in both
// themes. Fails on a policy refusal, a page error, a duplicate id or any serious or critical
// axe-core finding, and saves a screenshot of each page.
// Usage, from the repository root, after `npm ci` in dashboard/ and a fixture build:
//   (cd app && dx build --platform web --features fixture)
//   node app/check/browser.mjs app/target/dx/kbl-app/debug/web/public [screenshot-dir]
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { launch, serve } from '../../scripts/lib/browser.mjs';

const [built, shots] = process.argv.slice(2);
if (!built || !existsSync(join(built, 'index.html'))) {
  console.error('usage: node app/check/browser.mjs <dx web public dir> [screenshot-dir]');
  process.exit(2);
}
if (shots) mkdirSync(shots, { recursive: true });
const root = resolve(new URL('../..', import.meta.url).pathname);
const policy = execFileSync('bash', [join(root, 'dashboard/kbl-csp.sh'), '--print'], { encoding: 'utf8' }).trim();
const axeSource = readFileSync(createRequire(join(root, 'dashboard/package.json')).resolve('axe-core/axe.min.js'), 'utf8');

// The build is the site's root, as it is in the image.
const server = await serve(resolve(built), { 'content-security-policy': policy });

// Before the page's own code: every refusal becomes a page problem, since Chrome does not
// report each one as a console error.
const watch = `document.addEventListener('securitypolicyviolation', (e) =>
  console.error('Content Security Policy: ' + e.violatedDirective + ' blocked ' + (e.blockedURI || 'inline') + ' ' + (e.sample || '')));`;

// Every view, and each kind of doc in the mode it opens in, as the fixture viewer. A third
// entry is what must be on the page once it is drawn.
const DOC = 'view=features&feature=f-views&tab=artifacts';
const PAGES = [
  ['home', ''],
  ['all', 'view=all'],
  ['blocked', 'view=blocked'],
  ['inbox', 'view=inbox'],
  ['features', 'view=features'],
  ['feature', 'view=features&feature=f-views'],
  ['feature-spec', 'view=features&feature=f-views&tab=spec', '.spec-tab .spec-margin .margin-here'],
  ['doc-spec', `${DOC}&doc=1`, '#editor-tab'],
  ['doc-spec-preview', `${DOC}&doc=1&mode=preview`, '#editor-preview-mode[aria-pressed=true]'],
  ['doc-api-form', `${DOC}&doc=2&mode=form`, '#model-form.api-form'],
  ['doc-model-form', `${DOC}&doc=3&mode=form`, '#model-form'],
  ['doc-flow-preview', `${DOC}&doc=4&mode=preview`, '#editor-preview-mode[aria-pressed=true]'],
  ['metrics', 'view=metrics'],
  ['spend', 'view=spend'],
  ['prices', 'view=prices'],
  ['workers', 'view=workers'],
  ['sources', 'view=sources'],
];

let failed = 0;
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
};

const page = await launch({ width: 1280, height: 800 });
await page.send('Page.addScriptToEvaluateOnNewDocument', { source: watch });
// Waits until the page's markup has stopped changing for a moment, so a check reads the drawn page.
const settled = async () => {
  let last = -1;
  for (let i = 0; i < 100; i++) {
    const size = await page.eval(`document.body.innerHTML.length`);
    if (size === last) return;
    last = size;
    await new Promise((ok) => setTimeout(ok, 150));
  }
};

async function axe(name) {
  await page.eval(axeSource);
  const result = await page.eval(`axe.run(document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa', 'best-practice'] })
    .then((r) => r.violations.map((v) => ({ id: v.id, impact: v.impact, nodes: v.nodes.length, help: v.help, targets: v.nodes.slice(0, 3).map((n) => n.target.join(' ')), why: v.nodes.slice(0, 3).map((n) => n.failureSummary) })))`);
  for (const v of result) console.log(`     axe ${name}: ${v.impact} ${v.id} (${v.nodes}) ${v.help} [${v.targets.join(' | ')}]`);
  for (const v of result) for (const [i, why] of v.why.entries()) console.log(`       ${v.id} ${v.targets[i]}: ${String(why).replace(/\s+/g, ' ')}`);
  const bad = result.filter((v) => v.impact === 'serious' || v.impact === 'critical');
  check(bad.length === 0, `axe ${name}: no serious or critical findings (${result.length} in all)`);
}

async function shoot(name) {
  if (!shots) return;
  const { cssContentSize } = await page.send('Page.getLayoutMetrics');
  const height = Math.min(Math.max(Math.ceil(cssContentSize.height), 800), 4000);
  const shot = await page.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true, clip: { x: 0, y: 0, width: 1280, height, scale: 1 } });
  writeFileSync(join(shots, `${name}.png`), Buffer.from(shot.data, 'base64'));
}

try {
  // A bare address with no theme follows the system's, here Chrome's default light.
  await page.goto(`${server.origin}/index.html?as=gabriel`);
  await page.waitFor(`!!document.querySelector('main.page')`, 60000);
  await settled();
  // The title carries the viewer's Needs you count, "(3) KBL", or is "KBL" with none.
  check(/^(\(\d+\) )?KBL$/.test(await page.eval(`document.title`)), 'the page sets its title without eval');
  check(await page.eval(`document.documentElement.dataset.theme`) === 'light', 'with no theme in the address the page follows the system theme');

  // Each theme with each accent: violet is specimen-dark's, orange swaps in KBL's amber.
  for (const [theme, accent] of [['dark', 'violet'], ['light', 'violet'], ['dark', 'orange'], ['light', 'orange']]) {
    for (const [name, query, expect] of PAGES) {
      const label = `${name} ${theme}${accent === 'orange' ? ' orange' : ''}`;
      await page.goto(`${server.origin}/index.html?${query ? `${query}&` : ''}as=gabriel&theme=${theme}${accent === 'orange' ? '&accent=orange' : ''}`);
      await page.waitFor(`!!document.querySelector('main.page')`, 60000);
      await settled();
      check(await page.eval(`document.documentElement.dataset.theme`) === theme, `${label}: drawn in the ${theme} theme`);
      check(await page.eval(`document.documentElement.dataset.accent`) === accent, `${label}: drawn with the ${accent} accent`);
      if (expect) check(await page.eval(`!!document.querySelector(${JSON.stringify(expect)})`), `${label}: the doc opens as asked (${expect})`);
      const dupes = await page.eval(`(() => { const seen = new Map(); for (const e of document.querySelectorAll('[id]')) seen.set(e.id, (seen.get(e.id) || 0) + 1); return [...seen].filter(([, n]) => n > 1).map(([id]) => id); })()`);
      check(dupes.length === 0, `${label}: no id is used twice${dupes.length ? ` (${dupes.join(', ')})` : ''}`);
      await axe(label);
      check(page.problems.length === 0, `${label}: no refusals or page errors${page.problems.length ? `\n       ${page.problems.join('\n       ')}` : ''}`);
      await shoot(`${name}-${theme}${accent === 'orange' ? '-orange' : ''}`);
    }
  }

  // Replay: nothing is explained until the scrubber is let go, then only what was recorded.
  await page.goto(`${server.origin}/index.html?item=gh-2226&as=gabriel`);
  await page.waitFor(`!!document.querySelector('.replay input[type=range]')`, 60000);
  await settled();
  const explained = () => page.eval(`[...document.querySelectorAll('.replay h4')].map((h) => h.textContent).join(',')`);
  check(await explained() === '', 'replay: nothing is explained before the scrubber moves');
  await page.eval(`document.querySelector('.replay input[type=range]').focus()`);
  const press = async (key, code) => {
    for (const type of ['keyDown', 'keyUp']) await page.send('Input.dispatchKeyEvent', { type, key, code: key, windowsVirtualKeyCode: code });
    await settled();
  };
  const step = () => page.eval(`document.querySelector('.replay input[type=range]').value`);
  const last = Number(await step());
  await press('ArrowLeft', 37);
  check(await explained() === 'So far,Right now,Why', 'replay: letting go explains the step');
  check(Number(await step()) === last - 1, 'replay: the left arrow moves the scrubber back one step');
  await press('Home', 36);
  check(Number(await step()) === 0, 'replay: Home moves the scrubber to the first step');
  await press('End', 35);
  await press('ArrowLeft', 37);
  // Up and down are also the page's keys for the next and previous item.
  await press('ArrowUp', 38);
  check(Number(await step()) === last, 'replay: the up arrow moves the scrubber on one step');
  check(await page.eval(`new URLSearchParams(location.search).get('item')`) === 'gh-2226', 'replay: the arrow keys leave the open item open');
  await axe('replay');
  check(page.problems.length === 0, 'replay: no refusals or page errors');
  await shoot('replay');
} finally {
  await page.close();
  await server.close();
}

if (failed) {
  console.error(`${failed} check(s) failed`);
  process.exit(1);
}
console.log('app browser checks ok');
