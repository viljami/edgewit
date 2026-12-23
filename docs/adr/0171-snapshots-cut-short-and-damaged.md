# 0171. A snapshot cut short ends, and a restore is whole or fails

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025, ADR 0064 and ADR 0066.

## Context

Tests that kill a node during a snapshot and damage the files of a repository found three faults:

- A snapshot in progress is marked so in its `snapshot.json`. A node killed meanwhile left the mark for good. The snapshot could not
  be restored, and a snapshot policy without a time limit waited for it for ever, so one power cut at the wrong moment
  ended a device's backups. OpenSearch keeps running snapshots in the cluster state and ends those of a lost node.
- A restore passed over a shard that the snapshot lacks and answered `"failed": 0`, with documents missing.
- A restore that met a damaged file answered an error but left the index it had begun, with a part of its documents. A
  snapshot with a damaged `snapshot.json` could not be deleted.

## Decision

- **A snapshot names the process that takes it:** the cluster's uuid, the node's id and when the process started
  (`taker` in `snapshot.json`). A snapshot in progress whose process is gone counts as ended wherever it is read: `PARTIAL`
  with the missing shards as failed, or `SUCCESS` when every shard was written.
- **A process is gone** when it is an earlier run of the node that reads, or a node that is not live in the cluster. One of
  another cluster, which may use the same repository, is left alone, and so is one that an older release began.
- **A node writes the end down** for its own snapshots after a start, so that the other nodes see it too. It tries again every
  minute while a repository cannot be reached.
- **A restore refuses an index with a missing shard,** with OpenSearch's `wasn't fully snapshotted - cannot restore`, before it changes
  anything. With `"partial": true` it restores the rest and counts the missing shards in `failed`, as OpenSearch does.
- **A restore that fails deletes the indices it created.** OpenSearch leaves them red. The global state, if it was asked for, stays
  restored.
- **A snapshot whose description is damaged can be deleted.** An error about a damaged file names the file.

## Consequences

- A policy goes on after a crash: it reports the cut snapshot as failed and takes the next one on schedule.
- A node cut off from its cluster while it takes a snapshot shows the snapshot as `PARTIAL` to the others until it ends it itself.
- Clients that restored snapshots with missing shards now get a 500 unless they ask for `partial`. That was a silent loss of
  documents, so it counts as a fix.
