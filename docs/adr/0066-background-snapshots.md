# 0066. Background snapshots

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025 (`fs` snapshots), ADR 0064 and ADR 0065.
Third part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

Until now a snapshot was complete when its answer came, whatever `wait_for_completion` said. A large snapshot held
the client's connection for as long as it took, and tools that start a snapshot and then poll `_status` (as
OpenSearch's snapshot management does) never saw one running.

## Decision

- **A snapshot is taken in three steps.** `start` checks the name, picks the indices, and writes the snapshot's
  description (`snapshot.json`) with `in_progress: true`. Since every node sees the repository, every node now
  lists the snapshot as running. `shards` writes the primaries of the indices that description names. `finish`
  counts the shards written, sets the end time and clears the mark.
- **`wait_for_completion=false` (the default) answers `{"accepted": true}` after `start`**; the other two steps run
  in the background. A refused snapshot (taken name, missing index) is still refused in the answer.
  `wait_for_completion=true` runs every step before answering, as before.
- **In a cluster** the coordinating node runs `start` itself, then sends `shards` to every live data node and runs
  `finish` itself, as a background task unless the client waits. The step is named in the
  `x-edgewit-snapshot-part` header (`start`, `shards`, `info`), which only a coordinating node sets.
- **A running snapshot** shows `state: IN_PROGRESS`, no end time and no shard counted in `GET`, and appears in
  `_snapshot/_status` and `_snapshot/{repository}/_status`, its unwritten shards `STARTED`. It cannot be restored
  (500 `snapshot_restore_exception`, "unsupported snapshot state [IN_PROGRESS]") or cloned (404
  `snapshot_missing_exception`, since OpenSearch does not see it in the repository yet). Deleting it stops it: the
  writer checks before each index, and `finish` removes any shard written after the description went.
- `in_progress` is left out of a finished description, so snapshots written before 3.26.0 read unchanged.

## Consequences

- A large snapshot no longer holds a connection, and monitoring tools see it run.
- A node that stops while a snapshot runs leaves it `IN_PROGRESS`; deleting it removes it. Resuming or failing such
  a snapshot on restart comes with snapshot management policies (C11).
