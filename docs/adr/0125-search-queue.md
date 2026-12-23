# 0125. A bounded queue for searches

Status: accepted. Spec §4 (node and cluster APIs), §5 (searches), §6 (configuration).

## Context

Every search ran at once, on up to 512 threads, and the next ones waited in a queue without an end. A node that got
more searches than it could run became slow for all of them, answered long after their clients had given up, and showed
none of it: `_cat/thread_pool` was all zeros. ADR 0103 limits the memory of the searches that run, not how many there
are.

OpenSearch runs searches in a pool of one and a half threads per core plus one, lets 1000 more wait, and refuses any
further one with a 429.

## Decision

- **Searches run in a pool with OpenSearch's size and queue**: `_search`, `_count`, `_msearch`, scrolls, points in
  time, SQL and PPL. The pool counts searches; it is not a set of threads. A search holds its place until it has
  stopped, also when its client has left, and one that waits gives up its place when its client leaves.
- **A search past the queue gets OpenSearch's answer**: 429 `search_phase_execution_exception` "all shards failed",
  caused by a `rejected_execution_exception` with OpenSearch's text. The text is Java's description of its thread pool.
  Clients and tools look for it, so Edgewit keeps the class names and leaves out the addresses of the objects.
- **The settings are `thread_pool.search.size` and `thread_pool.search.queue_size`**, under OpenSearch's names in the
  configuration file, as `EDGEWIT_THREAD_POOL__SEARCH__SIZE` and `…__QUEUE_SIZE`, or as the variables OpenSearch's
  image takes. `_cluster/settings` changes the queue's size and refuses to change the pool's, as in OpenSearch.
- **`_nodes/stats/thread_pool`** reports `search`, with OpenSearch's keys, and `_cat/thread_pool` its counts. Edgewit
  has none of the other pools.

## Consequences

- With more searches than cores, each one runs on its own share of the machine and the rest wait their turn, instead of
  all running slowly together.
- **Documented divergences.** The pool counts a search once, not once for each shard, so a search is refused whole:
  there is no 200 with some shards refused, and `failed_shards` names no index. An `_msearch` takes one place, and its
  searches are refused together, each with its own error in a 200. OpenSearch 3.10.1 accepts a new
  `thread_pool.search.queue_size` but keeps the old queue until the node restarts; in Edgewit it takes effect at once,
  and a negative one is no limit. `cluster.thread_pool.search.size` is not recognized. The searches inside `_reindex`,
  `_update_by_query` and `_delete_by_query` do not wait in the pool.
- **In a cluster a node runs the shard searches of other nodes in the same pool, but never refuses them**: they wait.
  A cluster's coordinating node can so far refuse only its own part of a search. Refusing shard searches changes the
  cluster code and follows with the memory of forwarded writes (ADR 0120). Superseded by ADR 0139 in vNEXT: they are
  refused too, and the shard's next copy is asked.
