# Walkthrough: spec to delivery on project-scoped pools

The walkthrough in [KBL builds KBL](../design/kbl-builds-kbl.md#walkthrough-specify-project-scoped-agent-pools),
step 13. The feature is project-scoped agent pools, and its testable requirement is **a KBL worker with an empty queue
must not claim a ready Felix item**, which `dev/check-bound-workers.mjs` checks.

This record covers each of the five steps:
- what the code does for it;
- what step 13 fixed;
- the links still missing.

It was made by reading the code paths and their tests. A hands-on run, with a person driving the dashboard against a
GitHub App that can save, is still owed. Like the step 2 baseline, it needs an operator, and it should confirm or
correct each line here.

## 1. Edit, preview, leave and come back

- **Works.**
  - Markdown kinds edit and preview in the editor.
  - Leaving with changes asks first: Back, another view, sign-out and closing the page.
  - A draft is keyed by tracker, feature, person, artifact and base commit.
- **Fixed.** Drafts were in the tab's `sessionStorage`, so closing the tab lost them. They are now in `localStorage`, so a
  reload, a closed tab or a new tab brings the same draft back for the same person, artifact and base.
  - The editor's words say "in this browser", and the status says the text is not in the repo.
  - Signing out clears every draft, and the README says to sign out on a shared device.
- **Missing.**
  - The editor opens empty. To start from the repository's text, the person opens a copy of the file from their computer.
  - The tracker keeps a stored copy only of a feature's spec at its published commits (`/v1/work/features/spec/copy`), not
    of every linked artifact. Loading the published text needs a read of an artifact's text at the commit ingest last read ([#659](https://github.com/GetFelix/KBL/issues/659)).

## 2. Save to a pull request, edit again, update it

- **Works.**
  - `savePlan` picks a new pull request, or an update of the person's own pull request at its head.
  - `saveState` says how the last save ended.
- **Fixed.** The editor labels where the text stands, in four labels a person can tell apart (`saveLabel`):
  - **Draft in this browser**;
  - **Save pending**;
  - **PR open**, which says the default branch keeps the published text until it merges;
  - **Published at** the commit ingest last read.
- **Missing.** Whether the pull request merged or was closed comes from ingest reading a new commit. The page doesn't read
  the pull request's own state, so a closed-unmerged PR still reads **PR open** until the artifact is saved again ([#660](https://github.com/GetFelix/KBL/issues/660)).

## 3. A stale tab, no write grant, a failed save

- **Works.**
  - A conflicting save keeps the draft and says so.
  - The next save goes to a new pull request based on the commit ingest last read.
  - A missing grant, missing access, an expired save and a refused save each have their own words and keep the draft.
- **Fixed.**
  - A draft kept under an older base was invisible once ingest read a newer commit, because its key names the old base. The
    editor now finds it and offers it, saying that saving it would replace the file and undo what changed since. It links
    GitHub's comparison of the two commits, with **Restore it here** and **Discard it**.
  - After a conflicting save, the editor links GitHub's comparison from the text's base to the newer version.
- **Missing.** The comparison is GitHub's view of the two commits, not the person's draft against the newer text. An
  in-page comparison needs the same artifact text read as in step 1. `spec_diff` in the wasm already renders a line diff
  for published spec copies ([#659](https://github.com/GetFelix/KBL/issues/659)).

## 4. The requirement changes while a worker holds the item

- **Works.**
  - A claim records the rulings version the worker built on (format 30).
  - `work_context` hands the worker the feature's rulings, and `rulings_seen` records the version it read.
  - When a decider commits a changed ruling, the commit panel lists the items built on older rulings for the decider to
    mark stale, which opens rework items. Nothing changes the holder's work on its own, and no unapproved draft reaches it.
  - The spec diff view compares published commits.
- **Missing.** The holder is not told mid-attempt that the rulings moved. It learns at its next `work_context` read, or
  when its item is marked stale ([#661](https://github.com/GetFelix/KBL/issues/661)).

## 5. Trace from requirement to delivery and back

- **Works.**
  - Artifacts link to items by section through the document relationships.
  - An item's card shows its pull request, checks and stage.
  - A fix completes only with a pull request in its project (step 7).
- **Missing.**
  - From the published requirement, the page lists linked items, but not the regression evidence: the check run that
    proves the requirement.
  - From a pull request, the page finds the item, but the decision that justified the behavior is a ruling on the
    feature, linked from the item's context and not from the pull request ([#662](https://github.com/GetFelix/KBL/issues/662)).
