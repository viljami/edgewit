# 0137. A search asks the next copy of a shard

Status: accepted. Spec §5 (cluster mode). Amends ADR 0024 (searches read replicas), ADR 0094 (scroll), ADR 0095 (point
in time) and ADR 0091 (`_validate/query`). Issue 377.

## Context

A search picks one copy of each shard and asks its node. When that node was gone, or did not hold the shard, the whole
search failed with a 503, even with another copy in sync:

- after a node died, until the cluster counted it as gone;
- for a moment while a shard moved or a replica took over, because the nodes do not learn a new cluster state at the
  same instant. A cluster that says it is `green` could answer 503.

OpenSearch asks the shard's next copy, and reports the shard in `_shards.failed` when no copy is left.

## Decision

- **A shard whose node is gone, not ready, or does not hold it goes to the next copy**, as `preference` orders them.
  This covers `_search`, `_count`, `_msearch`, opening a scroll or a point in time, and `_validate/query`.
- **Any other error fails the search at once**: a bad query, a memory limit or too many buckets would fail on every
  copy.
- **When every copy was asked, all are asked again for up to 2 seconds**, against the newest cluster state. That covers
  the only copy of a shard while it moves. OpenSearch does not wait.
- **A shard no copy of which answers is in `_shards.failed`**, and the other shards' results are returned.
- **When no shard could be read, the answer is OpenSearch's 503** `search_phase_execution_exception` ("all shards
  failed"). It was a 400, which clients do not retry.

## Consequences

- With a replica of every index, a node that dies fails no search. A cluster test kills a node and searches in a loop
  until the cluster has noticed.
- A search on a shard without a live copy takes up to 2 seconds longer while its node still counts as live.
- A later page of a scroll, or a search on a point in time, still fails when its node is gone: only that node has the
  pinned view.
