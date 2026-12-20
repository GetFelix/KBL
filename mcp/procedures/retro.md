# kbl-retro: learning from a repo's repeated failures

For `retro` items. The fold opens one when a repo collects enough failure signals since its last
retro. The claim's `retro` names the repo and lists each signal: its kind, the item, the attempt and
the offset of its record. Context has one `signal_*` entry per signal with what that record says.

Required result: at most one proposal through `work_retro_propose`, or none when the signals share
no cause. Never a commit, a pull request, a rules change or a procedure file of your own.

1. Read every signal with `work_context` on the retro, and the rules in effect with `work_rules`.
   Read the repository's code and history where a signal names a file or a check.
2. Find the one cause behind the most signals: a rule nobody wrote down, a check agents skip, a step
   a procedure leaves out. Name it plainly. A cause behind one or two signals is not a pattern.
3. Propose the smallest change that would have prevented them: new rules text (`rules`, the whole
   text as it should read), one rules check with the CI check that runs it (`check`), or an edit to
   a work procedure (`procedure`, such as `kbl-fix`, as text a person applies). When the retro's
   `group` says review comments opened it and they are about one concern in one part of the code
   that a reviewer could look for, propose a review check instead (`review_check`, with a short
   `name`, the `paths` globs it covers and the `text` a reviewer checks against). Cite in `signals`
   the offsets of the signals it explains, and say in `why` how it would have stopped each kind.
4. Propose nothing when no shared cause stands out, the signals are outages or flaky checks, or the
   fix is work rather than a rule. Say so with `work_progress`.
5. Complete the item with `work_complete`. A person accepts or rejects the proposal; you cannot.
