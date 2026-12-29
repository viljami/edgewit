# 0479: The documents a bulk job takes

- Date: 2026-12-29
- Changes: [ADR 0419](0419-parameters-of-every-request.md), [ADR 0396](0396-the-rate-of-a-bulk-job.md)

## Context

`_delete_by_query`, `_update_by_query` and `_reindex` read a search body, and Edgewit took only its `query`. The rest was read and
dropped without a word, so "delete the 1,000 oldest", a `sort` with `max_docs`, deleted any 1,000. In a cluster each data node
counted `max_docs` for itself, so three nodes deleted up to three times as many. OpenSearch reads the matches with a scroll, which
obeys the whole search or refuses it.

## Decision

- **The whole search counts:** `sort`, `slice`, `min_score`, `post_filter`, `terminate_after` and `timeout`, in the body, in the
  `source` of `_reindex`, and as `sort`, `terminate_after` and `search_timeout` in the URL of the by-query requests. `size` is the
  size of a batch. What a scroll refuses is refused with OpenSearch's errors.
- **Matches are chosen before the first write** when the search says more than a query: their addresses and sort values are
  held, up to `max_docs`, not the documents. A plain query still goes shard by shard.
- **A search past its `timeout` writes nothing** and answers a 408 with `timed_out: true`, as OpenSearch does.
- **In a cluster `max_docs` is that of the whole request.** The node that got the request asks every data node what it would take,
  as a count or, with a `sort`, as sort values. It then tells each node its share in a header. Without `max_docs` nobody is asked.
- **While a node older than 34.0 is in the cluster**, it would not understand the question and write. So a limit counts for
  each node, as before, and a limit with a `sort` is refused.

## Not chosen

- One node reads all matches and writes through `_bulk`, as OpenSearch does: every document would travel twice.
- Shares sent as lists of ids: exact also when documents change between question and answer, but as large as the job.

## Consequences

- The error for a bad search comes before anything is written on any node.
- Between question and share another client may write. A node then takes its first documents of that moment, never more than its
  share.
- With `max_docs` the search runs twice on each node.
- `slices` still cuts nothing, so with it `max_docs` is not rounded down for each slice as in OpenSearch.
- Requests that were accepted and partly ignored are now obeyed or refused: a major version.
