# 0115. Searches stop at their timeout and when nobody waits

Status: accepted. Spec §4 (node and cluster APIs), §5 (search).

## Context

A search ran to its end, however long that took. `timeout`, which OpenSearch Dashboards and most clients send, was
accepted and ignored, and so was the cluster setting `search.default_search_timeout`. When a client gave up and closed
its connection, the search went on using a CPU for an answer nobody would read; a client that retried added another.
On a small device a few such searches are enough to starve everything else.

OpenSearch checks a search's time while it collects documents and while it expands a pattern into terms, on a clock
that moves about every 200 ms. A search past its `timeout` answers 200 with what it found and `"timed_out": true`. A
search whose client closes the connection is cancelled.

## Decision

- **One clock and one signal for each search, on its thread.** A search runs on one blocking thread, so its clock (from
  its `timeout`) and its stop signal live in thread-locals, as its memory does (ADR 0103). Nothing is added to the
  collectors' or scorers' types, there is no other thread pool, and a search without a `timeout` never reads the clock.
- **Where a search looks.** After every block of 1024 documents that an aggregation collects; every 1024 steps of a
  sort, of a scorer that finds or skips documents, and of the expansion of a `regexp`, `wildcard`, `prefix`, `fuzzy` or
  phrase prefix into terms; before each block of a sort by a number; between segments and shards; and at every
  bucket that is merged, rendered or filled by `top_hits`.
- **Late is late everywhere.** A loop that stops marks the search late, and from then on no collector takes another
  document. This matters inside a `bool`: a `must_not` whose expansion was cut short would let documents through that
  it excludes. What a late search shows are documents that match; it only lacks some.
- **Time to show what was found.** At its `timeout` a search stops looking. It then has half its `timeout` again, and
  500 ms at least, to merge and render, and shows the buckets it has by then. So an answer comes within one and a half
  times the `timeout` (or the `timeout` and half a second), however many buckets it found.
- **A search nobody waits for stops.** The search's signal is set when its request is dropped, which happens as soon as the
  server sees the connection (or the HTTP/2 stream) close. The search then ends with a `task_cancelled_exception` that
  nobody reads. In a cluster the coordinating node's own request to the other nodes is dropped with it, so they stop the
  same way. This holds for `_search`, `_count`, `_msearch`, scrolls, points in time, SQL and PPL.
- **`timeout` travels in the search's body,** where every node already accepts it. The URL's `timeout` and the default are
  written there by the node the client asked. A node that stopped early says so in the header
  `x-edgewit-timed-out` of its answer, not in the answer itself, so the messages between nodes stay as they were: an older
  node ignores the `timeout` and the header, and its part runs to its end as before.
- **Later steps get the time that is left.** Searches a coordinating node runs one after another (a point in time's
  nodes, remote clusters, `top_hits`, `filters` and collapsed `inner_hits`) are sent the time left as their `timeout`.
- **`search.default_search_timeout` is the `timeout` of a search that gives none.** A `timeout` of `-1` turns it off for one
  search.

## Consequences

- On 1M documents, a sort by a keyword field that takes 5.5 seconds answers in 0.52 seconds with `timeout: 500ms`.
  Searches without a `timeout` run at the same speed as before.
- **Documented divergences.** The clock is exact, where OpenSearch's moves about every 200 ms: a `timeout` of a
  few milliseconds cuts searches short that OpenSearch would finish. It covers the whole search on a node, not each
  shard. A pattern whose expansion passes the `timeout` answers 200 with `"timed_out": true`, where OpenSearch fails with
  a 500 `time_exceeded_exception`. `_count` ignores the default, because its answer cannot say that it stopped early;
  OpenSearch would count less without saying so. SQL, PPL, scrolls, `_reindex`, `_update_by_query`, `_delete_by_query` and
  rollup jobs have no `timeout`, and the default does not apply to them.
- **What cannot be interrupted.** Inside tantivy: compiling an automaton for a pattern, reading one block of a posting
  list, and seeking in an intersection or a union of term queries that tantivy scores itself. Outside it: merging
  one shard's aggregation states, sorting the buckets found, and rendering the hits of a page (at most
  10,000). Each is short next to a search.
- Not covered here: cancelling a search through `_tasks`, `search.cancel_after_time_interval`, and
  `allow_partial_search_results`.
