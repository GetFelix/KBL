# KBL as a software factory

A software factory is a line that takes an idea to running code in stations. Each station has its own workers, a
check that work must pass before it moves on, and a record of what went through. The point is that the line, not one
person's attention, carries the quality: a change cannot skip a station, and anyone can read afterwards how it was made.

In KBL the stations are kinds of work, the workers are agents of any vendor (or people), and the checks between
stations are held by a person or by evidence the author did not write. KBL itself makes no model calls. It schedules the
work, holds the gates, and keeps every step on one [Felix](https://github.com/GetFelix/felix) log, so the line can be
audited and replayed.

## The stations

1. **Spec.** A feature's spec cannot publish until every requirement names its proof: a check, a property-based test or a
   holdout scenario ([requirements and their proof](design/spec-editor.md#requirements-and-their-proof)). A repo can also ask
   for requirements in a fixed shape ([requirement shape](design/spec-editor.md#requirement-shape)).
2. **Plan.** Publishing opens a `split` item. Its agent posts the plan, and none of it runs until a person approves the
   whole cut, its order and its cost ([approving the plan](design/feature-spaces.md#approving-the-plan)).
3. **Intake.** Issues come in from GitHub, Azure DevOps, Jira and GitLab once each. Triage and gathering context are
   work an agent claims, and a person accepts the result, by hand or by a [triage policy](work-tracker.md#accepting-routine-triage-by-policy), which can be
   [replayed](work-tracker.md#replaying-a-policy) against past triage before it is set.
   An issue from someone without write access waits for a person before any agent reads it
   ([outside authors](work-tracker.md#outside-authors)).
4. **Build.** Each attempt has exactly one holder. Every claim carries the repo's
   [standing rules](work-tracker.md#standing-rules), an agent's questions draw on an
   [ask budget](work-tracker.md#the-ask-budget-and-assumptions), and a hard fix can be tried several ways at once
   ([best of N](work-tracker.md#best-of-n)).
5. **Checks.** The tracker records each check's result on the head commit; the author's word does not count
   ([check evidence](work-tracker.md#check-evidence-on-the-head-commit)). A red check becomes
   [fix work](work-tracker.md#failed-checks-become-fix-work), a red default branch becomes
   [one fix for the break](work-tracker.md#a-red-default-branch-becomes-fix-work), a failure inherited from that break is
   [not the request's to fix](work-tracker.md#failures-inherited-from-the-default-branch), and checks that fail and then
   pass on the same commit are [flagged as flaky](work-tracker.md#flake-suspects).
6. **Review.** A review is work too, claimed by a reviewer who is never the author
   ([review as work](work-tracker.md#review-as-work)). A repo can name [review checks](work-tracker.md#review-checks)
   scoped to paths, and a person can set [holdout scenarios](work-tracker.md#holdout-scenarios) that the builders never
   see. The [review limit](work-tracker.md#the-review-limit) pauses new fixes while people are behind on review.
7. **Merge.** A person merges. [Risk lanes](work-tracker.md#risk-lanes) sort requests into low, medium and high risk
   and record what a lane-based auto-merge would have done, in shadow only.
8. **After the merge.** Deploys, rollbacks and reverts are recorded on the merged item
   ([deploys and reverts](work-tracker.md#deploys-and-reverts)), and a merged change gives its
   [provenance](work-tracker.md#provenance), an in-toto statement of how it was made, built from the log.
9. **Learning.** When failures pile up in a repo, a [retro](work-tracker.md#retro) item asks an agent for the shared
   cause and one change to the rules, which a person decides on. The [architecture station](work-tracker.md#architecture-station)
   keeps a repo's architecture files in line with its code.

## What is not built yet

The stations run, but the claim that they let one person supervise far more work is still being measured
([the supervision plan](design/supervision.md)). Lane-based auto-merge records what it would do and acts on nothing.
[KBL builds KBL](design/kbl-builds-kbl.md) is the milestone for running the whole line on KBL's own work.
