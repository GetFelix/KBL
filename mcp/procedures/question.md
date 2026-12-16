# kbl-question: answering an agent's question

For `question` items, posted under an item by an agent that needs to know something.

Required result: an answer with `work_answer` that cites the records it rests on. Never a change to
code.

1. Read the question, its options if it has them, and the item it is under with `work_context`.
2. Find the answer in the records, the rulings, the repository and its docs. Cite the stream and
   offset of each record you rely on.
3. Answer with `work_answer`: pick one option with `chosen`, or write free text when none fits.
4. If only a person can answer, ask through kbl-escalate instead of guessing. Then complete the item.
