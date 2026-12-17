// The decision loop against the dev stack (docs/design/kbl-builds-kbl.md, step 8): a worker
// asks and dies, two dashboard tabs answer the same question at once, and exactly one answer
// reaches the worker that takes the item next.
//   1. w1 claims an item and asks with options and a recommendation; its process is killed;
//   2. two answers to the question go out together, as from two tabs: one is taken, the other
//      refused as answered already, and the log holds one answer;
//   3. a second answer sent after the first one landed is refused the same way;
//   4. w2 claims the original item (format 14: an answer requeues it), and its work_context
//      holds the question and exactly the answer that was taken.
// It raises the log to format 14 if it is lower, so it runs after the checks that need less.
//
//   cargo build -p kbl-mcp -p kbl-tool -p kbl-tracker && node dev/check-decisions.mjs
import {
  agent as spawnAgent,
  check,
  createRun,
  felixToken,
  giveUpAfter,
  killAll,
  newRunId,
  personCall,
  personRecord,
  raiseFormat,
  startTracker,
  TRACKER_URL,
  workLog,
} from "./lib/stack.mjs";

const RUN = newRunId("decisions");
const tokens = {
  agents: { "tok-dw1": "dw1", "tok-dw2": "dw2" },
  people: { "tok-gab": "gab", "tok-ana": "ana" },
};
const timing = { KBL_CLAIM_VISIBILITY_MS: "8000", KBL_EXTEND_EVERY_MS: "1000" };

giveUpAfter(180, "the decision loop check");

const felix = await felixToken();
createRun(RUN, "decision loop check");
const agent = (name) => spawnAgent(felix, RUN, name, { ...timing, KBL_TRACKER_URL: TRACKER_URL, KBL_TRACKER_TOKEN: `tok-${name}` });

async function takeNext(who, want, seconds) {
  const until = Date.now() + seconds * 1000;
  for (;;) {
    const reply = await who.tool("work_next", { wait_seconds: 3 });
    if (reply.claimed && reply.item.id !== want) {
      await who.tool("work_release", { item: reply.item.id, reason: "not this check's item" }).catch(() => {});
      continue;
    }
    if (reply.claimed || Date.now() > until) return reply;
  }
}

// What a person's call answers: ok, or the refusal's text.
async function attempt(token, body) {
  try {
    await personCall(token, "/v1/work/questions/answer", body);
    return { ok: true };
  } catch (e) {
    return { ok: false, why: e.message };
  }
}

const item = `${RUN}-ask`;
const answersOf = () => workLog().filter((r) => r.item === item && r.kind === "answer");

const tracker = await startTracker(tokens);
try {
  await raiseFormat("tok-gab", 14);
  await personRecord("tok-gab", { kind: "imported", item, source: "check", upstream_id: item, title: "which cache" });
  await personRecord("tok-gab", { kind: "accepted", item, tier: 0 });

  // 1. The worker asks, then dies.
  const w1 = await agent("dw1");
  const first = await takeNext(w1, item, 30);
  check(first.claimed && first.item.id === item, "dw1 claimed the item");
  const asked = await w1.tool("work_ask", { question: "which cache is meant?", options: ["read", "write"], default: "read" });
  check(typeof asked.offset === "number", "dw1 asked with options and a recommendation");
  w1.kill();

  // 2. Two tabs answer at once, each naming the question it showed.
  const [a, b] = await Promise.all([
    attempt("tok-gab", { item, question: asked.offset, text: { text: "the writer is the slow one" } }),
    attempt("tok-ana", { item, question: asked.offset, chosen: "read" }),
  ]);
  check([a, b].filter((r) => r.ok).length === 1, `exactly one of two answers at once is taken (${JSON.stringify([a, b])})`);
  const refused = [a, b].find((r) => !r.ok);
  check(/no_open_question|not_open_question/.test(refused?.why ?? ""), `the other is refused as answered already: ${refused?.why}`);
  check(answersOf().length === 1, "the log holds one answer");
  const taken = answersOf()[0];

  // 3. A tab that answers after the answer landed is refused the same way, and appends nothing.
  const late = await attempt("tok-gab", { item, question: asked.offset, chosen: "read" });
  check(!late.ok && answersOf().length === 1, "a late answer from another tab is refused and appends nothing");

  // 4. The replacement worker gets the original item back with the one answer in its context.
  const w2 = await agent("dw2");
  const next = await takeNext(w2, item, 30);
  check(next.claimed && next.item.id === item, "dw2 claimed the original item after the answer");
  const read = await w2.tool("work_context", {});
  const answers = read.context.filter((e) => e.entry === "answer");
  check(answers.length === 1, `dw2's work_context holds exactly one answer (${answers.length})`);
  // Either tab can win. work_context renders a picked option as the answer's text, and
  // free text as written, so the taken answer reads as its option if it has one.
  const want = taken.chosen ?? taken.text?.text;
  check(answers[0]?.text?.text === want, `and it is the answer that was taken (${JSON.stringify(answers[0])})`);
  check(read.context.some((e) => e.entry === "question"), "and the question it answers");
  await w2.tool("work_complete", { item });
  void tracker;
} finally {
  killAll();
}
