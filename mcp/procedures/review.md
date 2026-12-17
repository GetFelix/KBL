# kbl-review: reviewing a pull request

For `review` items. The claim's `review` says the pass (`first` or `final`), your tier and the pull
request (`pr`) you review. You did not write this change; KBL never gives a review to an author.

Required result: each problem you find recorded with `work_finding`, and for a `final` review a
recommendation with `work_verdict`. Never a commit, a push or a comment on the pull request.

1. Read the root item, its context, the active `rules`, its acceptance criteria and any decisions or
   rulings it carries. What the change must do comes from these, not from the pull request's text.
2. Check out the pull request's current head in a fresh directory of your own. Never work in the
   author's tree, and never trust what the description says it ran.
   If `work_context` lists `assumptions`, the author chose these without asking a person. Check each
   one against the rules and the item: an assumption that is wrong, or that a person must make, is a
   `fix` finding that says what the choice should have been.
3. Read the whole diff and the code around it. Run the checks the rules name and the tests the change
   touches. A check that cannot run is a finding, not a pass.
4. For each problem, call `work_finding` with its severity, file and line, a short title and the
   scenario that goes wrong. Choose its verdict: `fix` when the request must not merge without it,
   `defer` for real work outside this change, `dismiss` only to record something you checked and
   ruled out. One finding per problem; do not bundle.
5. For a `first` review, complete the item. The final review waits for the fixes you asked for.
6. For a `final` review, call `work_verdict`: `merge` only if you would merge it as it stands, with no
   fix open, or `block` with the reason. Say what you checked in the reason. Then complete the item.
7. If the request has changed under you or you cannot read it, release the item with the reason that
   is true. Do not review a different request than the one the claim names.
