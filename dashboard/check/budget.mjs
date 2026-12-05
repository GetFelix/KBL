// The performance budget, in one place so docs, the node test and the browser check agree.
export const ITEMS = 10_000;
export const FOLD_BUDGET_MS = { browser: 1000 };
export const PAINT_BUDGET_MS = { firstUseful: 3000, fullLoad: 6000 };
// The dependency graph's layout of a feature at its ceiling (200 items, 1000 links), cold, in the wasm build.
export const GRAPH_ITEMS = 199;
export const GRAPH_LINKS = 1000;
export const GRAPH_BUDGET_MS = { developer: 50, ci: 150 };
