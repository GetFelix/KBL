A supervisor can bind its workers to one project: `project = { source, repo }` in the supervise config. The tracker
records the binding on `worker_started` (log format 32) and holds the worker to it on every claim and peek, assigned
or fresh, whatever filter the worker sends: a worker with an empty queue stays idle instead of taking another
project's work, a `repo` for another project is refused (`outside_project`), the same name on another source is
another project, and `work_progress` refuses a pull request in another repo (`pr_outside_project`). On a log below
format 32 the supervisor pauses its pool instead of starting workers unbound. The new golden log is `format_32`.
