# 0088. The change feed in a cluster

Status: accepted. Spec §5 (`GET /_edgewit/{index}/_changes`). Milestone 4 of ADR 0074 (without primary terms in
the cursor), and milestone 2 of ADR 0087 (cross-cluster replication from leaders of any size).

## Context

Until now a node answered the change feed from its own shard copies, and a shard whose primary was elsewhere was a
503. So a follower index (ADR 0087) could only follow a leader whose primaries were all on the node it reached, and a
client of the feed had to know where each primary was.

## Decision

- **Any node answers, reading each shard from its primary.** The node parses the cursor against the index's shard
  count, then reads each shard where its started primary is: its own copy, or the primary's node over the transport
  (`/_cluster_internal/feed`, one shard and position per request). The page is then built from the shards' reads
  exactly as a single node builds it, so ordering, paging, `next` and the exact expiry check are unchanged.
- **Errors are the single node's.** An expired position is the shard's 410, a position past the shard is its 400,
  and a shard without a started primary is 503 `unavailable_shards_exception`.
- **Cross-cluster replication reads through it.** A leader node answers a follower from the whole leader cluster, so
  leaders of any size can be followed, through any node the remote's seeds name.

## Consequences

- Followers of the feed and follower indices no longer need to know where primaries are.
- The cursor does not carry primary terms yet. After a failover a promoted replica holds every acknowledged write,
  so a follower reading it from the same positions sees each document's latest state; a write the old primary
  answered but never replicated cannot be acknowledged, so it is not missed. Carrying terms in the cursor, to tell a
  follower that the history it read from was replaced, is left to a later milestone.
