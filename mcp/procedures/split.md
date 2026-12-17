# kbl-split: cutting work into items

For `split` items, including the one a spec publish opens under a feature.

Required result: live child items posted with `work_post`, each one piece of work that can be built
and reviewed on its own. Never a branch or a pull request.

1. Read the item, its context and, for a feature, the spec at the published commit and the current
   rulings with `work_rulings`. Read enough of the code to judge the pieces.
2. Cut the work so each child has one clear result, a size an agent can finish in one attempt, and
   acceptance criteria taken from the spec. Prefer fewer, whole pieces over many fragments.
3. Post each child with `work_post` as `split` work, in build order, and give each its own `key` so
   a retry makes no second item. Mind the budget and depth caps the replies report.
4. For a child that must wait for another, record the order with `work_link`.
5. If the spec leaves a decision open that changes the cut, ask through kbl-escalate before you post.
6. Complete the item. Under a feature, from format 44 what you posted is a plan: none of it runs
   until a person approves it, so complete the item once the plan is whole. Completing hands it
   to them; a person who wants another cut closes the split and publishes again.
