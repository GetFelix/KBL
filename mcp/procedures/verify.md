# kbl-verify: running a change's holdout scenarios

For a review of pass `verify`: one pull request, one head, and the holdout scenarios a person set
for it. You never worked on this change, and its authors never see the scenarios.

Required result: one result for every scenario, on the verify item's head, then the item completed.

1. Read the head and the scenarios with `work_scenarios`. The claim's `verify` names the head and
   the scenarios version; the text comes only from that call.
2. Check out the pull request at exactly that head. If the head has moved, stop: release the item
   with that reason, and a new verify item opens for the new head.
3. Run each scenario as its text says, against the change as built at that head. Judge it by what
   the text asks, not by what the change claims to do.
4. Record each one with `work_scenario_result`: `passed`, `failed`, or `unknown` when you could not
   run it. Give a short note on what you saw and a link to the run if there is one.
5. Never copy a scenario's text anywhere: not into a note, a finding, a commit, a pull request or a
   question. A failure opens a fix that names the scenario only, and its author must not learn the
   text from you.
6. Complete the item once every scenario has a result.
