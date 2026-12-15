# The KBL builds KBL pilot

How to measure the pilot in [KBL builds KBL](design/kbl-builds-kbl.md#9-define-what-really-usable-means) (step 14) and
start Stage B. The pilot is the first two weeks of daily use on a durable installation (`dev/local.sh`), with KBL and a
second repository each worked by its own pool.

## The report

```text
kbl-tool work pilot --days 14 --to-ms <end of the window> --observations pilot-observations.json
```

It reads `work.events` with the same Felix credentials as `kbl-tool work export`, folds it with the core's fold, and
prints one row per criterion in section 9: the target, the raw count beside the percentage, and met, missed or
**untested**. `--format json` gives the same rows with the counts per project. It writes nothing.

A criterion is untested when nothing in the window exercised it, when its observation is missing, or when a share has
fewer than five cases: zero observations are never a pass. An untested row says what it needs.

What comes from the log:

- **Wrong-project claims.** Every claim in the window by a worker bound to a project, compared with the project of the
  claimed item (the same ancestry rules as `work_context`). Claims by unbound workers are counted and not judged.
- **Lost questions.** Questions asked in the window, answered, still open (with the oldest's age, reported apart),
  and *ended unanswered*: the attempt or the item ended before anyone answered, so nobody can now. The inbox reads the
  same fold, so an open question in the log is one the inbox shows. Whether an answer reached the next attempt's
  context is checked by `dev/check-decisions.mjs`, not here.
- **Questions answered in KBL**, the numerator of "directly from the inbox".
- **Merged pull requests linked to a KBL attempt** in `--kbl-repo` (default `GetFelix/KBL`), the numerator of "managed
  through KBL".
- **Concurrent projects**: projects with a claim and a finished attempt in the window.

What a person observes, in the observations file. Every field is optional, and one left out leaves its criterion
untested:

```json
{
  "onboarding_minutes": [4.2],
  "idle_reason_seconds": [25],
  "status_seconds": [48],
  "first_misleading": ["Paused reads as stopped"],
  "routine_roots": 31,
  "routine_roots_prompted": 2,
  "answers_out_of_band": 1,
  "restarts": 4,
  "work_lost_in_restarts": 0,
  "kbl_merged_prs": 27
}
```

- `onboarding_minutes`: one per repository added. Start the clock when the operator chooses Add project on an
  installed system, and stop it at the first confirmed claim, not when the supervisor accepts the request. Use a
  repository with at least one known eligible issue.
- `routine_roots` and `routine_roots_prompted`: the distinct routine roots attempted, and those that needed an
  instruction outside KBL to start, redirect or resume an agent. An answer through the inbox or a normal PR review is
  not an intervention. Write down the reason each time an operator leaves KBL, and file it as a usability defect.
- `answers_out_of_band`: agent questions answered anywhere but the inbox.
- `restarts` and `work_lost_in_restarts`: normal restarts and upgrades (`dev/local.sh stop`/`start`, `dev/local.sh upgrade`, see
  [upgrades.md](upgrades.md#upgrade)), and the claims, questions or proposals any of them lost.
- `kbl_merged_prs`: every merged development pull request of the KBL repository in the window, from GitHub. Agree on
  exclusions, such as automated dependency updates, before the pilot starts. The KBL queue is not the denominator: it
  cannot show work that bypassed it.

## The comprehension exercise

Someone who did not start the pool, with the dashboard open on Home, and no explanation of the UI. Time each question
from when it is asked to a correct answer, and stop at two minutes.

1. Which project is active, and how many items are open in it? (part of `status_seconds`)
2. What is blocked, and on whom? (part of `status_seconds`)
3. Pick a worker that is not working. Why is it idle? (`idle_reason_seconds`)
4. What is the next thing a person should do? (part of `status_seconds`)

`status_seconds` is the sum of questions 1, 2 and 4. Write down the first label that misled them, or the first link
they looked for and did not find, in `first_misleading`, and file it.

## Reporting

Publish the report's table in the pilot's issue, with the observations file beside it, and keep the two repositories
apart: the JSON's per-project counts. Report raw counts with every percentage. A row that stays untested at the end of
the window is reported as untested, with what it needed.

## Starting Stage B

Stage B (section 8) puts the rest of the usability backlog into KBL and has one or two agents work `GetFelix/KBL`,
supervised from the dashboard. Start it when:

- the installation has passed the restart drill (`dev/check-restart.mjs`) and the step 2 baseline is recorded;
- the KBL project is added, its rule's reviewer is chosen, and the issues already open are queued for triage (Add
  project, then "Queue triage for existing issues");
- a pool is bound to the KBL project and started from the dashboard (Workers, then Start agents), with a count of one
  or two;
- the pilot's window is set, the exclusions for `kbl_merged_prs` are agreed, and the observations file is started.

Each time an operator leaves KBL to prompt, redirect or unblock an agent because of a product limitation, it is
recorded as a usability defect, with the reason, in the milestone that follows this one.
