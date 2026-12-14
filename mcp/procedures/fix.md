# kbl-fix: the fix procedure

Required result: a pull request that meets the item and the rules, linked with `work_progress`.

1. Read the item, its context, the active `rules` and any decisions or rulings it carries. Read the
   acceptance criteria if it has them; if it has none, say in your plan what done means.
2. Investigate the code involved before deciding on a change.
3. If a decision needs a person, ask through kbl-escalate before you build on a guess.
4. Report a plan with `work_progress`, make a branch and report it.
5. Make the smallest complete change. Add or update the tests that show it works.
6. Run the checks the rules name and the repository's own checks. Fix what fails; do not skip them.
7. Review your diff against the item and the rules, then open the pull request with what you ran
   and what it showed, and report it with `work_progress`.
8. Complete the item.
