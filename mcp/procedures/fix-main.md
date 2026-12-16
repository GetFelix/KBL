# kbl-fix-main: making the default branch green

For `fix_main` items. The claim's `fix_main` names the repo, the red head, the failing check and its
link, and `suspects` lists the roots merged since the branch was last green. Context `main_log` has
the end of the failing job's log.

Required result: a new pull request against the default branch that makes the failing check pass,
linked with `work_progress`.

1. Read the failure and `main_log`, then reproduce it locally at the red head. If it does not
   reproduce, check the job's link for an outage or a flaky check before you change anything.
2. Find the cause among the suspects. Prefer a fix to the cause over a revert; revert a suspect only
   when its fix is not small and clear, and say so.
3. Report a plan with `work_progress`, make a branch off the current default branch and report it.
4. Make the smallest change that turns the check green, with a test where the failure was a bug.
5. Run the failing check and the repository's checks, open the pull request with what failed, the
   cause and what the checks show now, and report it with `work_progress`.
6. Complete the item. If the branch went green on its own while you worked, release it saying so. If
   the cause is an outage or something you cannot fix, release it with the reason that is true.
