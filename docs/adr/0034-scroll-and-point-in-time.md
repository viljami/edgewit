# 0034. Scroll and point in time

Status: accepted. Spec §5.

## Context

Exports (`elasticdump`, Logstash's OpenSearch input, `helpers.scan`) read whole indices with scroll, and newer clients
and Dashboards' CSV export page with a point in time (PIT). Both need a search that sees the index as it was when the
context opened, page after page, while writes and refreshes go on. `search_after` already paged, but over the last
refresh.

## Decision

- **A context pins one tantivy searcher per shard.** A tantivy `Searcher` holds its segments open, so the shard as it
  was stays readable until the searcher is dropped, whatever merges and refreshes happen meanwhile. A search runs on one
  blocking thread from start to end, so a context's searchers are put in force with a thread-local
  (`edgewit_core::search::pinned`): `Shard::searcher` answers the pinned one when there is one. No search function
  takes a new parameter.
- **A scroll page is a `search_after`.** The first search appends the `_shard_doc` tie-breaker (the shard number in the
  high 32 bits of the document key) to the client's sort, or `_score` then `_shard_doc` when the client gave none, and
  each next page starts after the last hit sent. A page costs one query; no hit list is held between pages. The
  tie-breaker leaves the hits' `sort`, and `sort` leaves them entirely when the client gave no sort, as in OpenSearch.
  Aggregations come with the first page only.
- **A PIT is the pinned searchers alone.** A search with `pit` on `/_search` runs the client's request, `search_after`
  included, over them.
- **Limits follow OpenSearch:** a keep-alive of at most a day (`search.max_keep_alive`,
  `point_in_time.max_keep_alive`), at most 500 open scrolls and 300 open PITs, refused with OpenSearch's 429. A
  context past its keep-alive is dropped the next time any context is used, so forgotten scrolls cannot pile up past
  the caps. Pinned segments stay on disk while their context lives.
- **Ids are opaque base64** of a kind and a number. Requests, answers and errors follow OpenSearch 3.10, checked by the
  compat tests against the oracle.
- **A single node only.** A cluster refuses scroll and PIT with a 400: a context would have to pin searchers on every
  node holding a shard, and route each page there. (ADR 0094 lifts this for scroll, ADR 0095 for point in time; ADR 0096 adds `slice`.)

## Consequences

- Contexts live in memory: a restart frees them, and a client sees `search_context_missing_exception` (404), as after
  an expiry.
- A failure for a context that no longer exists names shard -1 and no index, where OpenSearch, which still knows the
  shards of an expired PIT, names each one.
- `slice` and permission checks on the PIT's own indices (a `pit` search needs `indices:data/read/search` on `*`) are
  not done yet.

## Amendment: exact totals (vNEXT)

A scroll counts every hit, as in OpenSearch, instead of stopping at 10,000; `track_total_hits` other than `true` is
OpenSearch's 400. A body without it gets `track_total_hits: true` before it is read, so the nodes of a cluster see it too.
