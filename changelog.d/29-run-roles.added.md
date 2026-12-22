`kbl-tool run create` makes Felix roles for the run's planner, workers, runtime and viewers from the design's grant
table, and assigns each to the run's identity at `--issuer`. `--viewer` adds a person. Creating a run now needs the
right to manage RBAC policies and assignments.
