# kbl-fix: the fix procedure

Required result: a pull request that meets the item and the rules, linked with `work_progress`.

1. Read the item, its context, the active `rules` and any decisions or rulings it carries. Read the
   acceptance criteria if it has them; if it has none, say in your plan what done means.
2. Investigate the code involved before deciding on a change.
3. If a decision needs a person, ask through kbl-escalate before you build on a guess.
4. Report a plan with `work_progress`, make a branch and report it. If the item has no `files` entry,
   add one with `work_context` naming the files you expect to change.
5. Make the smallest complete change. Add or update the tests that show it works. For each test you
   record with `decide` and `revert_check`, end a commit message with the trailer
   `Kbl-Revert-Test: <test>`, the same name as in `revert_check`, so CI can run the check again. Name
   a test the repo's test command finds by that name, in a test file, at most 8 per pull request; an
   empty commit can carry a trailer. If you rename or drop a test you claimed, record a `decide` with
   its old name and `failed_without_fix` false, which withdraws the claim.
6. If the repository keeps an `architecture/` directory, keep it true in the same change: add, move
   or remove the parts, types, methods and `uses` links your change adds, moves or removes. Start
   from the `architecture` slice in `work_context`: a call your change adds between two parts that
   no `uses` there covers, and none in `lifted`, is a link to add. Run
   `kbl-tool arch check`, and `kbl-tool arch calls` where you can index the code; its list of calls
   with no link and files no part describes is what to add. When you change a declared type's or
   method's signature, change its `signature` too; declare a type `arch calls` names as one other
   parts call into when your change adds it or its callers.
   A `uses` link your change adds between two components or containers is a structural change,
   which a person decides: the request does not merge until one covers it. When the item is under
   a feature, propose a ruling with `work_propose_ruling` that names each such link in `edges` and
   says why the dependency should exist, then go on. Prefer a change that needs no new link.
7. Run the checks the rules name and the repository's own checks. Fix what fails; do not skip them.
8. Review your diff against the item and the rules, then open the pull request with what you ran
   and what it showed, and report it with `work_progress`.
9. Complete the item.
