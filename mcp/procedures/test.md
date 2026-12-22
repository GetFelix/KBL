# kbl-test: following up an item with tests

For `test` items, posted under an item whose change needs more tests.

Required result: the tests the item asks for, in a pull request or pushed to the parent's open pull
request, reported with `work_progress`.

1. Read the item, its parent and the parent's pull request, and what the tests must show.
2. Write tests that fail without the behaviour they guard. Check that: revert the change locally and
   see them fail, then restore it and see them pass. Record that with `decide` and `revert_check`,
   and end the test's commit message with the trailer `Kbl-Revert-Test: <test>`, the same name as in
   `revert_check`. CI runs that check again where the repo has the job. If the commit is made already,
   add an empty one that carries the trailer.
3. Run the repository's checks. Push to the parent's branch if its request is open, else open a new
   one, and report it with `work_progress`.
4. Complete the item. If a test shows the change is wrong, do not change the code here: say so with
   `work_progress`, post the fix with `work_post` as a `proposal`, and release the item saying why.
