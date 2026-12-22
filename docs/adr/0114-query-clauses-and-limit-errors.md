# 0114. The clauses of a whole query, and the errors of the limits

Status: accepted. Spec §3 (search), §4 (cluster settings). Amends ADR 0008 (query size) and ADR 0103 (buckets).

## Context

`indices.query.bool.max_clause_count` (1024) was checked per `bool`, so many small `bool`s inside one another made a
query as large as its body could hold. OpenSearch counts the whole query. ADR 0008 left that out, because the count
depends on how Lucene rewrites a query, and refusing a query that OpenSearch runs is worse than running one it refuses.

`search.max_buckets` refused what OpenSearch refuses, but its 503, and the 429 of the memory limit when it was passed
while shards were merged, came without the error that OpenSearch puts around them. A client that reads
`error.caused_by` or `error.failed_shards` found nothing there.

## Decision

- **A query is counted as Lucene leaves it, after it compiled for the shard.** `search::clauses` follows the rewrites
  that decide the count and depend on the query alone: nested pure disjunctions and conjunctions join the `bool` around
  them; equal clauses count once; a clause that only adds to a score does not count in a filter; a clause on a field
  the index does not have counts nothing.
- **Two refusals, as in Lucene.** A `bool` with more clauses than the limit, those it took in included, is
  `too_many_clauses`. A query whose clauses together are more than one past the limit is `too_many_nested_clauses`:
  Lucene looks at the limit before it counts a clause, so exactly one more is accepted. A term, phrase or pattern
  is one clause; a number, date, address or point is two, because OpenSearch asks its index and its doc values.
- **Checked where whole queries run:** searches and what is built on them, `_count`, `_delete_by_query`,
  `_update_by_query` and `_explain`. `_validate/query` does not check, as in OpenSearch.
- **Buckets are counted in OpenSearch's order,** because the number in its error is where it stopped: ranges and filters
  before what is inside them, terms and histograms after. The sub-aggregations of a histogram's empty buckets count
  once. A `composite` that asks for a page larger than the limit is refused before anything is read.
- **The errors have OpenSearch's envelope.** A limit passed on a shard is a `search_phase_execution_exception` with
  the shard in `failed_shards`. One passed while the shards' answers are put together has an empty `reason`, the phase
  `fetch`, no `root_cause` and no `failed_shards`. Both name the limit's error in `caused_by`, as every search that
  fails on a shard now does, and `too_many_buckets_exception` shows `max_buckets`.

## How close the count is

The count was compared with OpenSearch 3.10.1 on random nested queries at a limit of 10, where nearly every query is
near the limit: of 1,400, Edgewit accepted or refused 1,377 as OpenSearch did, 1,364 of them with the same error, and
refused 11 that OpenSearch ran. The queries that differ nest `bool`s three deep with all four kinds of clause.

## Consequences

- A query of more than 1024 clauses over several `bool`s, which Edgewit accepted before, is a 400. Raising the setting
  restores it. No stored data changes.
- A client that read `error.type` of these two errors now finds `search_phase_execution_exception` there and the
  limit's error in `error.caused_by`, as with OpenSearch.
- **Documented divergences.** OpenSearch drops clauses that a shard's values decide, such as a range that holds all of
  them or none, and Edgewit counts them. The last word of a `match_phrase_prefix` counts as one clause, where OpenSearch
  counts the terms it expands to; a `fuzzy` clause does since ADR 0116. In deeply mixed `bool`s the count can differ by a few.
  OpenSearch also counts what is inside `terms` buckets it does not return, up to its `shard_size`; Edgewit counts what
  it returns.
