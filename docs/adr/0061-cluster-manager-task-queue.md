# 0061. The cluster manager's task queue

Status: accepted. Spec §3 (cluster APIs) and §5 (cluster mode). Builds on ADR 0022 (Raft cluster state). First
part of milestone C9 ("cluster state at scale") of the clustering plan.

## Context

OpenSearch's cluster manager runs every cluster state change through one queue, by priority and then by arrival.
It batches the changes that wait together and lists them in `GET _cluster/pending_tasks`. Edgewit sent each
command to Raft on its own: a burst of shard-started or node-join commands cost one log write and one state
publication each, and `pending_tasks` always answered nothing, so an operator could not see a busy manager.

## Decision

- **One queue on the manager.** `Cluster::propose` hands the command to a queue that one task drains. The task
  takes every waiting command (at most 256), orders them by priority (stable, so commands of one priority keep
  their order) and proposes them with openraft's `client_write_many`. They become consecutive log entries that
  are written, replicated and applied together. Each caller still gets the state version of its own command.
- **Tasks are listed.** Each queued command is a task with OpenSearch's priority and source: `shard-started`,
  `shard-failed`, `node-join`, `node-left`, `disk_threshold_monitor`, `cluster_reroute (api)` and so on. A
  metadata request is one task too, from when it waits for the manager's metadata lock until it is published:
  `create-index [logs], cause [api]`, `put-mapping [logs]`, `cluster_update_settings`. The commands such a
  request proposes are part of it and are not listed again. A task is executing once it holds the lock or its
  batch is proposed.
- **The API.** `GET /_cluster/pending_tasks` answers OpenSearch's `tasks` list (`insert_order`, `priority`,
  `source`, `executing`, `time_in_queue_millis`, `time_in_queue`), running tasks first, then by priority and
  arrival. `_cat/pending_tasks` shows the same rows. In a cluster both are answered by the manager, whichever node
  is asked. `_cluster/health` reports `number_of_pending_tasks` and `task_max_waiting_in_queue_millis` from the
  queue of the node that answers. A node outside a cluster applies each change as it comes and lists nothing.
  The security action is `cluster:monitor/task`.
- **No version gate.** The batch is ordinary log entries of existing commands, so older nodes apply it as before.

## Consequences

- An operator sees what the manager is working on and how long it waits.
- A burst of commands costs one Raft round, which matters as clusters grow (C9).
- **Divergences:**
  - Health is answered from the asked node's state, so its pending-task counts are the manager's only when the
    manager is asked.
  - Edgewit does not throttle tasks (`cluster_manager.throttling.thresholds`) yet.
  - `_cat/pending_tasks` ignores `time` and writes `timeInQueue` in the largest unit.
