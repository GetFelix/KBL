The architecture station opens a pass with reason `drift` when a repo's drift (links with no `uses` plus files no part describes) rises above its count when the repo's last pass closed, even before the sweep interval runs out: at most one a repo a day, never with one open, the station off or the team's 20 open. The pass names the parts whose count rose, and the app says what it is doing (#771).

The `format_62` golden state now also holds each repo's last drift parts.
