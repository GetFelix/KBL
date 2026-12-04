// TEMPORARY: CI breakdown of the fold's cost. Removed before review.
import { createRequire } from 'node:module';
import { PerformanceObserver } from 'node:perf_hooks';
import { test } from 'node:test';
import { bigLog } from '../check/fixture.mjs';

let mem: WebAssembly.Memory | undefined;
const Orig = WebAssembly.Instance;
(WebAssembly as any).Instance = function (m: WebAssembly.Module, i: WebAssembly.Imports) {
  const inst = new Orig(m, i);
  mem = inst.exports.memory as WebAssembly.Memory;
  return inst;
};
const { Folder } = createRequire(import.meta.url)('../.wasm-node/kbl_wasm.js');
let gcMs = 0;
let gcs = 0;
new PerformanceObserver((l) => l.getEntries().forEach((e) => { gcMs += e.duration; gcs++; })).observe({ entryTypes: ['gc'] });
const enc = new TextEncoder();

function run(n: number) {
  const p = (bigLog(n) as object[]).map((r) => enc.encode(JSON.stringify(r)));
  const f = new Folder();
  const per = Math.ceil(p.length / 8);
  const b: string[] = [];
  let grows = 0;
  let last = mem!.buffer.byteLength;
  gcMs = 0; gcs = 0;
  let t = performance.now();
  for (let i = 0; i < p.length; i++) {
    f.apply(i, p[i]);
    if (mem!.buffer.byteLength !== last) { grows++; last = mem!.buffer.byteLength; }
    if ((i + 1) % per === 0) { const t2 = performance.now(); b.push((((t2 - t) / per) * 1000).toFixed(1)); t = t2; }
  }
  const j0 = performance.now();
  const s = f.items_json();
  const j1 = performance.now();
  JSON.parse(s);
  const j2 = performance.now();
  console.log(`# diag ${n}: apply us/rec ${b.join(' ')} | items_json ${(j1 - j0).toFixed(0)} ms parse ${(j2 - j1).toFixed(0)} ms | mem ${mem!.buffer.byteLength >> 20} MiB grows ${grows} | gc ${gcs} ${gcMs.toFixed(0)} ms`);
  f.free();
}

test('fold cost breakdown', () => {
  run(1000);
  run(1000);
  run(10000);
  run(10000);
});
