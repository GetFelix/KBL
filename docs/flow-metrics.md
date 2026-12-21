# Flow metrics

The dashboard's Metrics dialog shows how work flows, what it costs and how much a
person had to step in. Every figure is derived from `work.events` by the same
fold the tracker runs, in the page (`metrics_json` in the `wasm` crate). No record
or format changes, and nothing is estimated or asked of a model. The Prometheus
endpoints are a different thing: see [metrics.md](metrics.md).

These are team numbers. None is per person or per agent, and none will be: a ranked
person turns a measure into a target.

## What counts

- **Accepted records only.** A record the fold refused changed nothing, so it counts
  nowhere. A `refused` record the tracker logs is not work either.
- **Window.** The last 7, 30 or 90 days. A stage stay belongs to the window where it
  ended. A done item belongs to the window where it last became done.
  The window ends now, or at the newest record when the browser clock is behind it; the
  dialog then says the clock is behind.
- **Done.** Merged, or finished work that needs no merge. An item reopened since is
  not done, so a redo or reopen counts the item once, when it is done again.
- **Done items.** The per-item figures below average over every item done in the
  window, of any kind (fix, review, triage). Items still open are never in them.

## Home: aging work and cumulative flow

Home draws two charts from the same fold, with no estimate in either.

- **Aging work.** Each open item is a dot in its stage, as high as it has sat there
  (the time since its recorded stage entry). A stage with enough finished stays also
  draws its own p50 (dashed) and p85 (solid) line; a stage without history draws none.
  A filled circle is within p50, a hollow one has no history to compare to, a triangle past p50, a diamond past p85, so the shape says it
  without the colour. Home draws the 300 oldest dots and says how many it left out.
- **Cumulative flow.** `flow_json(now_ms, days)` counts the items open in each stage at
  each of 14 instants spaced 24 h apart, the last one now (rolling 24 h steps, not calendar days), from the same stage stays as above. A child in the same stage as its parent counts once, under the parent, as on the board. Done and
  Closed items are in no band, so a bar's bands sum to the items open then. Each instant is
  its own bar: nothing is smoothed between days or projected past today. When the log
  has dropped old stays, the chart says the earliest days may undercount.

Both open Metrics on a click, and carry a text summary for screen readers.

## Time in each stage

p50 and p85 of how long items stayed in Triage, Needs you, Blocked, Ready, Held by an
agent, In review and Proposed before leaving it, by nearest rank. The stage of an
item is the fold's own (`State::stage`), re-read for the whole tree after each record
that can move it. A stay that has not ended is left out. Time is the records' own
timestamps, so a tracker clock that stepped back gives a zero stay, never a negative
or a huge one. The fold keeps the last 50,000 finished stays; a window that reaches
back past the oldest dropped one says so.

## Throughput

Items done per day and per week over the window. Weeks are counted back from now, so
the oldest may be a part week.

## Rework

Over the items done in the window, the count and the average per done item of:

- **Redos**: forks of an attempt (`redos` on the item).
- **Reopened**: accepted `reopened` records, whenever they happened, on those items.
- **Failed attempts**: accepted `released` records that failed (or gave no reason)
  and `gave_up` records. A release that waits on a person or on something outside
  KBL is not a failure.

## Cost

What the done items cost, from the recorded spend: the total, the average per done
item, and per model where usage was recorded by model. Failed attempts are part of
the item's cost. Cost reported with no model is in the total only. A model with no
price yet is marked: its cost is a floor, as in Spend.

## Supervision

For the items done in the window:

- **Items a person touched**: done items with at least one accepted record written
  by a person, and their share.
- **Records a person wrote** per done item: how often a person stepped in.
- **Waiting on a person**: per done item, the time spent in Needs you or In review
  over its life, p50 and p85.

With nothing done in the window the per-item figures show a dash, not zero.

## Scorecard

The Scorecard at the top of the Metrics page and `kbl-tool work scorecard` measure the
fixes merged in a window, so a published result can be checked against the log as it is
now. Both read the same fold (`scorecard_json` in the `wasm` crate).

A **merged fix** is a fix root, or a fix filed directly under a feature, closed as merged.
Reviews, triage, redo follow-ups, child work and items finished without a merge do not
count. A fix reopened later still counts, by when it first merged. A merge a person
recorded and upstream then shows did not happen is dropped.

| Measure | Figure | 95% interval |
| --- | --- | --- |
| Merged fixes per day | Merged fixes over the window's days, in 24 h steps back from its end | Bootstrap over days |
| Person touches per merged fix | Records a person wrote on the fix's tree | Bootstrap over fixes |
| Wait on a person | p50 and p85 of the time the tree's items sat in Needs you or In review. Two items waiting at once count twice | None |
| Escaped defects | Share of merged fixes that within 14 days of the merge were reverted, rolled back, reopened, or were the only suspect when the default branch turned red | Wilson |
| Cost per merged fix | Median, p85 and mean of the tree's cost. "At least" when a model has no price | Bootstrap over fixes, for the mean |

The bootstrap has a fixed seed, so the same records give the same interval.

**Under 20 merged fixes no rate is shown**, in any row. The counts are, and each
withheld figure says what it needs.

The figures are also broken down **by lane** (the lane the fix merged in; "no lane" for
a repo without lane rules) and **by model** (the model of each worker that claimed an item
in the tree; "unknown model" when none is recorded). A fix two models worked counts under
both and the row is marked. Nothing is broken down by agent or person.

Person minutes are not in the log. Escaped defects are only those KBL sees: an issue
filed against a change is not a record.

### Exporting

```sh
kbl-tool work scorecard --days 14 --format json   # or markdown, csv
```

The JSON names what it was computed from: the window, `at` (the last offset read), the
fold's digest (as `kbl-tool work digest` prints it for those records), the build, and
`command`, which prints the same bytes again with the same build, however many records
have been appended since. `--days` is 1 to 90. `--at` folds only up to that offset, and
without `--to-ms` the window then ends at the last record read.
