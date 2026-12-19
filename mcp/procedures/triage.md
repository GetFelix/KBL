# kbl-triage: the triage procedure

Required result: a `work_triage` answer, or a question through `work_ask`. Never a fix.

1. Read the root item it triages and its context. Find the code it is about and read enough of it to
   judge the work, not to do it.
2. Decide whether the item is ready: is it clear what done means, and in which repository?
3. If it is, answer with `work_triage`: a tier and a one-line reason, `size`, `depends_on` only for
   items that must land first, `related` for items that merely belong together, `duplicate_of` when
   it repeats one, and `split` when it is several pieces of work. When you can name the files the
   work will change, record them with `work_context` as a `files` entry, one path per line: it is how
   overlapping work is caught, and where the item shows on the repo's architecture map. When
   `work_context` has `architecture` with `unplaced` and `why: outside`, the paths you named fall
   in no part the map describes: say so in the triage reason, since the map is missing a part.
4. If it is not, name the specific gap and ask through kbl-escalate. "Needs more detail" is not a
   question; "Should the limit apply per team or per worker?" is.
5. Do not open a branch or a pull request.
