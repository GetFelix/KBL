An item's repo, for the work filter's `repo`, `work_context`'s `target` and the dashboard's rows, now comes from one
rule in the core: the nearest of the item and its ancestors with a target. Before, the filter and the dashboard read
only the item and its root, and the dashboard counted an Azure DevOps `org/project` that the filter did not. Each
dashboard item row also carries its `project` (`source:repo` in lower case, or null for Unassigned), and the fold's
`projects_json` counts each project's open items by stage, for the project workspaces to come.
