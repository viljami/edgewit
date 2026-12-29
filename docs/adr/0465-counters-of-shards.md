# 0465: Counters of shards

- Date: 2026-12-29

## Context

`_stats` answered with documents, disk use, segments and the searches of groups. OpenSearch 3.10.1 has sixteen metrics there, and 130 further columns in
`_cat/indices`, `_cat/shards` and `_cat/nodes` show the same figures. Dashboards and exporters read them as rates: writes a second, searches a second, time
in merges.

## Decision

- **Each shard copy counts its own work** from when it was opened: documents indexed, deleted, refused and left as they were; documents read and not found;
  searches, fetches, scrolls, points in time and suggestions; refreshes, flushes and merges; and the operations in the write-ahead log. The counters are atomics in
  memory. Nothing on disk changes, and a restart begins at zero, as in OpenSearch.
- **What adds to a counter is what adds to it in OpenSearch.** An update also counts as a read. A version conflict is a failed write, and a document that does not
  fit the mapping is none. A delete of a missing document is a delete. A count is a query and a fetch. A search that only suggests is no query.
- **An open scroll or point in time is current** at its shards until it ends, however it ends.
- **`_stats` has all sixteen metrics, and `level`** `cluster`, `indices` and `shards`. `fields`, `fielddata_fields`, `completion_fields` and `include_segment_file_sizes`
  add details.
- **A metric that Edgewit has nothing of is zero** rather than missing: the query cache, the request cache, the warmer, the memory of segments. Exporters
  read every field and stop at a missing one.
- **The three `_cat` lists have the columns of OpenSearch,** with the same names, short names, descriptions and order. Three text files hold them.
- **The heap of a node in `_cat/nodes` is what the `parent` circuit breaker counts,** of its limit. There is no Java heap. `ram` is the memory of the machine.
- **Between nodes, one request brings the counters of all shards of a node** (`/_cluster_internal/shards/counters`). A node of an earlier version has no such
  answer, and its cells stay empty.

## Left out

- `_nodes/stats?level=`, and `status_counter`.
- `commit` and `retention_leases` in the list of shards.

## Consequences

- A refresh writes a commit too, so it also adds to `flush.total`. A `_flush` with nothing to write adds nothing, where OpenSearch counts it.
- `_delete_by_query`, `_update_by_query` and `_reindex` read their matches in one search of each shard. OpenSearch counts one for each page, and a scroll.
- `_stats/suggest` is refused, and so is `_all` beside other metrics. OpenSearch refuses both.
- A next page asked for without `scroll` ends the scroll in OpenSearch, on those shards that gave hits to the page, and the pages after it lack their
  documents. Edgewit keeps the scroll until its time is up, so it stays in `scroll_current` that long.
