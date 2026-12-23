# 0103. A memory limit for searches

Status: accepted. Spec §3 (search, aggregations), §4 (node and cluster APIs).

## Context

One search could take a node down. A `terms` aggregation inside a `terms` aggregation on two keyword fields with
20,000 values each used 1.7 GB for 100,000 documents, and with more values the process ran out of memory and was
killed: every index on the node was unavailable until it restarted. `multi_terms` and `composite` did the same.

There were two causes. Each bucket kept a list with one place for every value of the field below it (a segment's
slot cache), so the memory grew with buckets times values, although each bucket saw only a few values. And nothing
counted what a search kept: `search.max_buckets` only limited the empty buckets a histogram fills in.

OpenSearch protects a node with circuit breakers: a search adds what its aggregations keep to the `request`
breaker, and fails with a 429 `circuit_breaking_exception` once the breaker's total would pass
`indices.breaker.request.limit` (60% of the JVM heap). It counts returned buckets against `search.max_buckets`.

## Decision

- **A bucket's slot cache starts small.** It is a map of the slots seen, and becomes a list of every slot only once a
  quarter of them was seen, when the list is the smaller of the two. Fields with at most 64 values get the list at
  once. A slot's key is still looked up once per segment, so the speed stays the same.
- **Searches count what they keep.** A search counts the bytes of its new buckets and their keys, the caches above,
  `cardinality` sets and sketches, `percentiles` digests, the buckets and hits it renders, the rows of a `composite`,
  and `top_hits` results. Growth is counted on the search's thread at the cost of an addition; after every block of
  1024 documents, every rendered bucket and every rendered hit, it joins the node's total, which is compared with the
  limit. Between two such checks a search that grew by another mebibyte looks at the limit itself and stops adding
  documents once it is past it, so one block of documents cannot overshoot by much. A search's count is given back when
  it ends, however it ends. The sizes are estimates: on aggregations that grew the process by 45 MB to 1 GB, the count was between
  0.7 and 1.4 times the real growth. About 20 MB that any search may use (column readers, the document store's
  cache) is not counted.
- **Past the limit the search fails, the node stays.** The error is OpenSearch's: 429 `circuit_breaking_exception`,
  `[request] Data too large, data for [<what>] would be [<bytes>/<size>], which is larger than the limit of
  [<bytes>/<size>]`, with `bytes_wanted`, `bytes_limit` and `durability: TRANSIENT`. `<what>` is `aggregations`
  while documents are collected, `<reduce_aggs>` when shards are merged, the aggregation's name when its buckets are
  rendered, `composite` or `hits`.
- **A rendered hit counts with its text.** It is kept as a value and then written out, to a buffer that doubles as it grows:
  1,500 hits of 200 KB took three times what was counted before.
- **`_msearch` and `_mget` count what they keep until they answer.** Their searches and reads run one after another, and each
  gives back its own memory when it ends. 60 searches in less than 1 KB took more than 3 GB and stopped the node. An item
  without room is a 429 in its place, and the others are answered.
- **The limit is `indices.breaker.request.limit`,** a cluster setting as in OpenSearch: a percentage of the node's
  memory or a byte size, 60% by default. The node's memory is the machine's (`MemTotal`), or the lowest memory limit
  of the process's control groups (cgroup v2 `memory.max`, v1 `memory.limit_in_bytes`) when that is less, so a
  container's or a systemd unit's limit counts. Where neither can be read (not Linux), there is no limit unless the
  setting is a byte size.
- **`search.max_buckets` counts every bucket a response returns,** all aggregations and levels together, as
  OpenSearch's does, besides the empty buckets a histogram would fill in. A `composite` or `multi_terms` counts the
  buckets of its page. A rollup job whose page of windows passes either limit halves its page and goes on.
- **`_nodes/stats/breaker`** reports the `request` breaker in OpenSearch's shape: `limit_size_in_bytes`,
  `limit_size`, `estimated_size_in_bytes`, `estimated_size`, `overhead` (always 1.0) and `tripped`.

## Consequences

- A search that would have killed the node now gets a 429 that a client can retry with a smaller request, and other
  requests go on. Searches that ran before run at the same speed (within measurement noise on 1M documents).
- Requests that returned more than `search.max_buckets` buckets through nested bucket aggregations, which OpenSearch
  refuses, are now refused too.
- **Documented divergences.** OpenSearch has more breakers (`parent`, `fielddata`, `in_flight_requests`); Edgewit
  has `request` only, and counts rendered hits in it. The 60% is of the node's memory, not of a JVM heap, and
  `indices.breaker.request.overhead` is not a setting. The wording of `<what>` differs for some stages. In a cluster
  each node counts its own part of a search: the coordinating node counts the merge and the rendering, but not the
  shard results it holds while they arrive.
- Not covered here: memory that is not a search's (indexing buffers, merges, request bodies), a limit by time
  (`timeout`, cancelling a search whose client left) and the size of regular expressions. They follow in the same
  milestone.
