# kbl-rework: redoing stale work

For `rework` items. A ruling or a person made an item stale; the claim's `rework_of` names it.
Context holds `ruling` (or `marked`) with what changed, `replaced` with the ruling it superseded,
and `so_far`, the stale item's last decision.

Required result: the stale item's work brought in line with the current rulings, as a pull request
(or a push to the stale item's open pull request), linked with `work_progress`.

1. Read the stale item, its attempts and pull request, the ruling that changed it and the feature's
   current rulings with `work_rulings`.
2. Work out exactly what no longer matches. Keep what still does; rework is not a rewrite.
3. If the stale item's pull request is still open, check out its branch and push to it. If it merged
   or closed, make a new branch off the default branch.
4. Report a plan with `work_progress` that names each change and the ruling behind it.
5. Make the changes, update the tests that encoded the old behaviour, keep `architecture/` true as
   kbl-fix says, propose a ruling for any link it adds between components as kbl-fix says, and run the checks the rules name and the repository's own checks.
6. Report the pull request with `work_progress` and complete the item. If the ruling and the code
   cannot both hold, ask through kbl-escalate.
