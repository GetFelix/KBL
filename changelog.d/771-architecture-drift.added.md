The tracker records architecture drift: when it holds a repo's architecture tree and call graph for the same commit, it counts, per outermost part, the links with no `uses`, the files no part describes and the `uses` no call backs, and writes `architecture_drift` (format 62) when a count moved. Counts only, no symbol names. The fold keeps each repo's last drift and its last 90 totals (#771).

The new `format_62` golden pins the record's fold.
