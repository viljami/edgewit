# 0183. What each part of a search took: profile

Status: accepted. Spec §5 (search body). Builds on ADRs 0045 and 0158.

## Context

`"profile": true` asks OpenSearch what each clause, collector, aggregation and fetch took on every shard. OpenSearch
Dashboards draws it, and people paste it when a search is slow. Lucene puts a clock around each query, scorer and
collector of the search itself.

Edgewit runs clauses together where it can: the words of a `match` in one pass over their postings, a nested `bool` as
part of the outer one, sibling metrics over one read of their field. A clock on each clause takes these apart, and could
change the last bit of a score.

## Decision

- **The answer comes from the search as it always runs.** With `profile` each shard then does the work again to time it,
  so hits, scores and aggregations are the same with and without it.
- **First the search as a whole.** `collector` has the time of the shard's query phase, finding the matches included, and
  `fetch` that of showing its page. Aggregations run one after the other there, each with a clock.
- **Then the query alone, with a clock on every clause.** A clause is a query of the request, under the name and
  description that Lucene gives it (`describe`, as in `_validate/query`). `breakdown` has `create_weight`,
  `build_scorer`, `next_doc`, `advance` and `score`; the four others are 0, as Edgewit has no such step. A clause's time
  includes that of its children.
- **`create_weight` includes compiling the clause.** Edgewit finds the terms of a pattern there, and reads the objects
  of a `nested` query. The search for documents that may match a `nested` query is shown as a child of it.
- **`post_filter` is a query of its own**, before the main one, as in OpenSearch.
- **In a cluster** each node profiles its own shards, and sends the result as one more state beside the aggregations'.
- **A 403 for users whose roles hide documents (`dls`).** The filter is a clause of the query, and the counts include
  documents it hides. The security plugin refuses such a search too.

## Divergences

- Children are Edgewit's: the words of a `match` are one clause, `ConstantScore(…)` has no child, and OpenSearch's own
  `FieldExistsQuery [field=_primary_term]`, which skips the hidden documents of `nested` objects, is not there.
- An aggregation's time includes the ones inside it, which are not listed. `top_hits` is not listed; it runs after the
  others as searches of its own. `debug` is left out.
- `id` is `[edgewit][index][shard]`, without a node id, and the network times are 0.
- `fetch` is one step, without the phases inside it.
- With `suggest` and no `query`, OpenSearch 3.10.1 answers a 500 (a null pointer). Edgewit answers both parts.

## Consequences

A profiled search costs about three times the search. The second and third run find the data in the page cache, so a
search that is slow because it reads from disk looks faster in `profile` than its `took`.
