# 0041. The tasks API

Status: accepted. Spec §5.

## Context

A `_reindex`, `_delete_by_query` or `_update_by_query` over many documents can run for minutes. Until 3.2 Edgewit
refused `wait_for_completion=false` with a 400, so a client had to hold the connection open for the whole run, could
not follow it, and could not stop it. OpenSearch runs each of them as a task: with `wait_for_completion=false` the
request answers `{"task": "<node id>:<number>"}` at once, `GET /_tasks/{task_id}` shows its counters and, once done,
its response or error, and `POST /_tasks/{task_id}/_cancel` stops it.
<https://docs.opensearch.org/3.10/api-reference/tasks/>

## Decision

- **Every by-query and reindex request is a task**, whatever `wait_for_completion` says: it runs on a blocking thread,
  keeps its counters in a shared `Progress` (edgewit-core) after each batch, and checks before each batch whether it was
  cancelled. A waiting request answers as before and leaves nothing behind; `wait_for_completion=false` answers the
  task id and keeps the result. The task ends when the work does, even if the client has gone.
- **Ids** are `<node id>:<number>`, numbers counted from 1 per process. The node id is the one `GET /_nodes` shows.
- **`GET /_tasks/{task_id}`** answers `completed`, `task` (OpenSearch's fields: `node`, `id`, `type`, `action`,
  `status`, `description`, `start_time_in_millis`, `running_time_in_nanos`, `cancellable`, `cancelled`, `headers`) and,
  once done, `response` (with every counter and the `throttled`/`throttled_until` strings OpenSearch stores) or
  `error`. `wait_for_completion=true` waits up to `timeout` (30 s by default), then answers 504 `timeout_exception`.
  OpenSearch's errors for a malformed id (400), another node's id and an unknown one (404).
- **`GET /_tasks`** lists the running tasks with `actions` (wildcards), `nodes`, `parent_task_id`, `detailed` and
  `group_by` (`nodes`, `parents`, `none`), and shows itself (`cluster:monitor/tasks/lists`), as OpenSearch does.
- **`POST /_tasks/{task_id}/_cancel` and `POST /_tasks/_cancel`** ask the selected running tasks to stop before their
  next batch; the work's answer then says `"canceled": "by user request"`. A task that is not running gives
  OpenSearch's `node_failures`.
- **Permissions:** `cluster:monitor/tasks/lists`, `cluster:monitor/task/get` and `cluster:admin/tasks/cancel`, as in
  OpenSearch.

- **`X-Opaque-Id`** (16.1.1): what a client calls its request comes back in the headers of the answer, a refusal by the
  security layer too, and is in the task's `headers`, on every node that runs a part.

## Consequences

- **Documented divergences.** Results are kept in memory, the last 1000, not in a `.tasks` index, so a restart forgets
  them and `.tasks` never appears in `_cat/indices`. Only by-query and reindex requests are tasks: searches, bulks and
  the like are not listed. `wait_for_completion` on `GET /_tasks` and `_cancel` is accepted and does not wait. Tasks
  have no `resource_stats` and no child tasks.
- In a cluster each node lists and keeps only its own tasks, and `wait_for_completion=false` is refused with a 400,
  because each node runs its part of a by-query or reindex request; following one across nodes is a later milestone.
