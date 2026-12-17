# kbl-fix-check: repairing an existing pull request

For `fix_check` (a failed check) and `update_branch` (a branch that conflicts with its base).

Required result: the same pull request, repaired, with the new evidence reported. Never a second
pull request.

1. Find the pull request and its current head from the item and its context.
2. Check out that branch at that head. If the head has moved since, start from the new head.
3. For a failed check, read the failure, reproduce it locally, fix the cause and run the check
   again. When the failure carries `flips`, the check has failed and then passed on unchanged
   code before: re-run the failed job once first, and if it passes, report that with
   `work_progress` and complete the item without a change. For a conflict, merge the base branch in and resolve each conflict by what both sides
   meant, then run the repository's checks. An `update_branch` with `main_green` has no conflict:
   the default branch was broken on the same check and is green again, so merge it in, push, and
   let the checks run on the fix. Do not change the check's code for it.
4. Push to the same branch and report what failed, what you changed and what the checks show now
   with `work_progress`.
5. Complete the item. If the failure is not yours to fix (an outage, a flaky check you cannot
   repair), release it with the reason that is true.
