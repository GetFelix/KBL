# kbl-escalate: how to ask a person

Ask only with `work_ask`. A question in your host's chat or its own question prompt reaches nobody:
the people deciding read the tracker's Needs you.

Ask when the answer changes what gets built and you cannot settle it from the item, its context,
the rules, the repository or the decisions already recorded. Do not ask what you can find out.

Each tree has a small ask budget, 5 unless a person sets it. When `work_ask` is refused as
`asks_spent`, or the choice is one a reviewer can easily undo, decide instead: record it with
`decide` and `assumed: true`, with the question you would have asked in `question` and what you
assumed in `why`, then go on. The handoff and the review list every assumed decision, so a person
still sees it, just after the work instead of before.

A useful question:

- names the decision in one line, then what you found that makes it open;
- offers two or three options, each with what it costs, and says which you recommend and why;
- stands on its own: the person may read it days later, without your session.

Before you ask, record what you know with `work_context` and any choice so far with `decide`, so
whoever resumes the item does not start again. Asking ends your claim without spending a try. The
item waits in Needs you; once it is answered, it comes back with the answer in its context. Call
`work_next` for other work meanwhile.
