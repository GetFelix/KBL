# Work map

The Work map view (`view=map`) draws every open item and what links it, so you can see
how the work in flight relates before you pick something up or unblock it.

![Work map](img/work-map.png)

## What it shows

- **Lanes.** One band per feature, then one per repo for work outside a feature, then
  one for anything with neither. A lane's label opens its feature.
- **Columns.** Order of work. An item sits to the right of everything it waits on,
  across lanes, using the same layered layout as the feature graph
  (`core::graph::layout`).
- **Links.**
  - *Waits*: solid arrow from what must finish first to what waits for it; dashed when
    already satisfied, faint when only derived.
  - *Splits*: dotted, from a parent item to the sub-tasks it was split into.
  - *Shared files*: amber dashed, between two open items that change the same files
    (from the overlap check).
  - *Related*: violet dotted.
- **Boxes** use the feature graph's status words and shapes and add how many items
  each one holds back.

Selecting an item lights up its chain: everything it waits on and everything that
waits on it, transitively, plus its direct shared-file and related neighbours. The rest
dims. Enter or double-click opens the item.

![A selected chain](img/work-map-selected.png)

A lane with three or more items that have no link folds them into one dashed box, so
the links stay in view; selecting the box shows them.

## Filters and the address

Map or List form, one lane, and a focus (blocked, needs you, moving) are in the
address, as are hidden link kinds and the selected item, so a link to the map opens
the same picture: `mview`, `mlane`, `mshow`, `mhide`, `mnode`. They are dropped when
you leave the view.

## Small screens and assistive tech

Under 720px the map shows as a list grouped by what needs you, blocked, in progress,
ready and waiting, each row saying what it waits on and what it holds back. The
drawing's boxes are in tab order lane by lane, each with a full spoken label.

![Phone list](img/work-map-phone.png)

## Where the data comes from

`State::work_map` in `kbl-core` builds lanes, nodes and links from the folded log; no
new records. It keeps closed prerequisites that open work still waits on and caps the
map at `MAX_MAP_NODES` (400), linked items first, saying how many it left out. The
browser build reads it through `Folder::work_map_json`, cached until the next record.
