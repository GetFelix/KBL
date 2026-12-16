# kbl-spec-update: writing a ruling into the spec

For `spec_update` items under a feature. The item carries the committed ruling's text, the spec's
path and the commit the ruling was made against.

Required result: a pull request that edits the spec so it says what the ruling decided, linked with
`work_progress`. Never a change to code, and never a second ruling.

1. Read the ruling and the feature's current rulings with `work_rulings`. The ruling is decided; your
   job is to write it down, not to reopen it.
2. Read the spec at the path given, at the current default branch, and find every place the ruling
   changes: the requirement itself, examples, acceptance scenarios and anything that now contradicts
   it.
3. Make a branch and report a plan with `work_progress`.
4. Edit the spec in its own style. Change what the ruling covers and nothing else. If the ruling is
   unclear or conflicts with another ruling, ask through kbl-escalate instead of choosing.
5. Open the pull request naming the ruling, report it with `work_progress`, and complete the item. A
   person merges it and publishes the commit.
