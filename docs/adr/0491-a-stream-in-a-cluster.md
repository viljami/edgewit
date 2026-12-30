# 0491: A stream in a cluster

- Date: 2026-12-29
- Extends: [ADR 0490](0490-documents-from-a-stream.md), [ADR 0128](0128-resync-after-a-failover.md)

## Context

An index that reads a stream worked on one node only. In a cluster, exactly one copy of a shard may read, and the copy that takes over has to know
where to go on. In OpenSearch the offset is part of the last commit, which segment replication copies. Edgewit replicates the write-ahead log, and
keeps the offset in a file beside it.

## Decision

- **The primary reads.** Its writes go to the replicas as any other write does.
- **The replicas keep the primary's offset** (`cluster::ingestion::keep`), in the same file. The primary sends it only after the documents before it, so an
  offset never covers a document that the replica lacks. The term and the primary are checked, as for a write: a node that lost its shard moves no offset.
- **A new replica hears the offset before it counts as in sync** (`hand_over`). So whichever copy takes over knows a place. It may be some seconds old: what is
  read twice is written twice, to the same end.
- **A shard that is told where to go on, or starts for the first time, reads nothing until every copy in sync keeps that place.** Otherwise one with
  `pointer.init.reset: latest` would start at another end after a failover, and leave out what came between.
- **`reset_settings` are part of the index** (`ingestion_resumed`), numbered. `_pause` and `_resume` run on the cluster manager, and the primary sees the new number wherever it
  is. The offset says which number it follows, so a reset counts once, also when the primary moves right after it.
- **`_state`, `_stats` and the check that a shard is paused ask every node.**
- **An older node would drop these fields.** Such an index can be made once every node knows them.

## Not chosen

- **The offset in the cluster state:** a change of the state for every shard every few seconds, for something only the copies of that shard need.
- **The offset in each record of the log:** always exact, but every reader of the log would have to know it, and an id made from the message makes reading twice harmless.

## Consequences

- A failover loses and doubles no document.
- An index without replicas loses a shard with its node, as every index does.
