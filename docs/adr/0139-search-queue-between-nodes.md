# 0139. The queue of searches between nodes

Status: accepted. Spec §4 (node and cluster APIs), §5 (cluster mode). Extends ADR 0125 (a bounded queue for searches)
and ADR 0137 (a search asks the next copy).

## Context

ADR 0125 refuses a client's search once 1000 others wait. In a cluster most of a search runs on other nodes, and what
one node asks another for waited in the same queue without a limit. A client could fill every data node through a
coordinating-only node, which has no shards and so refused nothing.

OpenSearch counts every shard's search on the node that runs it. A node with a full queue refuses, the coordinating
node asks the next copy, and a shard whose copies all refuse is in `_shards.failed`.

## Decision

- **A node refuses the parts of a search that other nodes ask for** when `thread_pool.search.queue_size` searches wait,
  as it does its clients' searches. This covers `_search`, `_count`, `_msearch`, opening a scroll or a point in time,
  and their pages.
- **A refused shard goes to its next copy,** as `preference` orders them. When every copy was asked and one refused, the
  shard fails at once: ADR 0137's two seconds of asking again would only add to the load.
- **A shard every copy of which refused is in `_shards.failed`** with the node's `rejected_execution_exception`, and the
  others' results are returned. When no shard is left, the answer is OpenSearch's 429 "all shards failed". It stays a
  503 when some shard had no copy at all.
- **Reducing the answers waits for its turn, and is never refused.** The nodes have done their work by then.
- **Freeing a scroll or a point in time does not wait in the pool:** it makes room.

## Consequences

- An overloaded cluster answers some searches with fewer shards, where it answered all of them late. Clients see it in
  `_shards.failed`, as with OpenSearch. This is a minor version, as the limit on writes between nodes was.
- The messages between nodes stay the same. In an upgrade a node of an older release passes the 429 on to its client,
  and does not refuse.
- **Documented divergences.** What a node is asked for in one request counts once, not once a shard. A page of a scroll
  or of a point in time is refused whole with a 429, and can be asked for again: no hit is skipped. A search with
  `inner_hits` on `collapse`, `top_hits` or `filters` runs further searches in a cluster; when a shard of one of them is
  refused, the whole search is a 429, because its numbers would be wrong. Of a remote cluster, a 429 is passed on only
  when it refused every shard; otherwise its refused shards are reported as shards without a copy.
