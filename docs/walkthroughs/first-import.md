# Walkthrough: first import

Connect a repository, see every open issue, then choose what runs. This is the path
[#781](https://github.com/GetFelix/KBL/issues/781) set out for v0.6.0, and it needs no label on any issue.

## 1. Connect

- **Quick start.** `KBL_INGEST_REPOS=OWNER/NAME dev/quickstart.sh`. The repository's rule has no label filter and
  `propose` mode, so every open issue arrives in Triage on the first poll. Add `KBL_INGEST_LABELS=a,b` to take only
  issues carrying those labels, or `KBL_INGEST_MODE=admit` to queue triage for agents as they arrive.
- **Dashboard.** Settings > Sources > **Add sources** (org admins). Pick the connection, type the repositories, and
  choose what to import:
  - **Import all open issues for review**: every open issue waits in Triage. Agents do nothing until you decide.
  - **Only issues with a label**: the same, for issues carrying any label you name.
  - **Let agents triage everything**: every open issue arrives with a triage and an augment item for agents.

  A form-made rule holds at most 500 open issues at a time (its Cap field raises it); matches over it wait upstream
  until some close.

  Press **Add and import**. The sources are saved and resumed at once. **Add, paused** saves them without reading
  anything, to check with a dry run first.

## 2. See why a source is empty

Each source row shows the open issues imported from it, the last import and the last read. With nothing imported, the
row names the first reason that applies, in this order:

1. It is paused.
2. The last read failed, with the HTTP status.
3. No worker is reading it: the gateway reports no completed read for its vendor.
4. Its rule's filter matched no open issue (the filter is named; open the source to see it). Until a read has
   completed since the source was added or changed, the row says it is waiting for the first read instead.
5. Its rule's cap is 0.

The gateway reports reads per vendor, not per repository, so "no worker" means no worker of that vendor has read. When
the gateway reports no read time at all, the row says that instead of guessing.

## 3. Choose what runs

Open Triage and mark the issues you want worked. Two bulk actions act on the selection:

- **Let agents triage** queues a triage and an augment item for each, through the admission backfill (the same ids,
  `<root>-t` and `<root>-a`, and the same recheck of each root as it is written). Idle workers take them. An issue
  from an author without write access is skipped, and the line says how many; open it to propose its triage.
- **Ready to fix** accepts the issues as specified, with no triage first. It is the same acceptance a single item has.

## 4. Switching a rule to let agents triage

Saving a rule that changes from `propose` to `admit` re-reads nothing, so the issues already in Triage stay there. The
rules form then asks "Also queue triage for N issues already waiting?" and queues them with the same backfill.
