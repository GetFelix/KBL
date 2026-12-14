# kbl-augment: the augment procedure

Required result: evidence added with `work_context` that a person or a later worker can rely on.

1. Read the item it augments and what is already known about it.
2. Gather evidence: reproduce the problem when you can, with the exact steps, inputs, versions and
   output; find the code paths involved and cite them as `file:line`.
3. Add it with `work_context`, keeping observations apart from hypotheses: what you saw, then what
   you think it means and how sure you are.
4. Do not change code. A fix you are confident of goes in the context as a suggestion.
