# kbl-resume: carrying on after an answer

For `resume` items, made when a person or an agent answers a question. Context holds `question`,
`answer` and `so_far`, the asker's last decision. You may not be the agent that asked.

Required result: what the asking item needed, carried on from the answer, as that item's kind would
finish it.

1. Read `question`, `answer` and `so_far` with `work_context`, then the asking item, its attempts,
   its branch and its pull request.
2. Take the answer as decided. Do not ask the same question again; ask a new one through
   kbl-escalate only if the answer opens a new gap.
3. Pick up the work where `so_far` left it, on the same branch or pull request, and follow the steps
   for the asking item's kind from there.
4. Report what you did with `work_progress`, and complete the item when the asker's required result
   is met. Release it with the reason that is true if it cannot be.
