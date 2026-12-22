# 0008. Search: indexed fields, structured queries, sorting and `_count`

Status: accepted (M5). Spec §5 search (v1 queries, paging and sorting), `_count`.

## Decision

- **Where it lives.** `edgewit-core::search` parses the body (`request`, `query`, `source`), turns a query into a
  tantivy query for one shard's mappings (`compile`, `column`), collects and orders hits (`collect`, `sort`) and
  renders them. `edgewit-core::json_tree` parses the body with line and column for every value, so parse errors
  carry OpenSearch's `line` and `col`. `edgewit::search` holds the four handlers (`GET|POST /{index}/_search` and
  `/_count`); `{index}` is an index expression, resolved like `DELETE /{index}` (names, `*`, commas, `_all`).
- **Indexed fields.** The tantivy schema gains one JSON field, `_fields`, holding every mapped value by its dotted
  path (`fields::extract`): keywords as raw terms (indexed and a fast column), `long`/`integer`/`short`/`byte` and
  dates (epoch milliseconds) as `i64`, `double` and `float` as `f64` (a `float` keeps `f32` precision), booleans as
  `bool`. One JSON field keeps the schema fixed while mappings grow (`PUT /{index}/_mapping` adds fields with no
  reindex). Values of fields added later are extracted from documents written after the change only; OpenSearch
  behaves the same.
- **Upgrade.** An index written before `_fields` existed is renamed to `tantivy.old` when it opens, rebuilt from
  its stored `_source` into a new `tantivy` directory, committed with the old commit's `_seq_no` payload, and then
  the old copy is deleted. A crash during the rebuild leaves `tantivy.old` whole, and the next start begins again.
- **Query execution.** Keyword `term`/`terms` use tantivy term queries on `_fields`; `ids` a term set on `_id`.
  Numbers, dates, booleans, keyword ranges and `exists` scan the field's fast column (`ColumnQuery`), which is
  simple and fast enough for an edge node's index sizes. (Since ADR 0031, a `term` or `terms` on whole numbers uses
  the numbers' postings instead.) Date `range` values go through date math (`now-7d/d`,
  `||` anchors, rounding up for `lte`/`gt`) and the field's or query's `format`.
- **Scores match OpenSearch 3.** Every v1 query scores its constant `boost`, except a `term` on a `boolean` field,
  which scores BM25 as OpenSearch's term query on a field without norms does. `bool` sums its scoring clauses in
  `f32`; `filter` and `must_not` add nothing; a `bool` of only `must_not` scores 0 and an empty one 1. Scores render
  with their shortest `f32` text.
- **Sorting.** By mapped field, `_score`, `_doc` or `_index`, with `order` and `missing` (`_first`/`_last`). Missing
  values sort as OpenSearch's: `i64` bounds for `long` and `date`, `i32` bounds for `integer`/`short`/`byte`/
  `boolean`, ±Infinity for `double`/`float` (shown as `"Infinity"`), `null` and last for keywords. A multi-valued
  field sorts by its minimum ascending and its maximum descending. Ties break by index name and then document
  order. `search_after` filters collected hits after the total is counted, so `hits.total` stays the full count.
- **Responses.** `took`, `timed_out`, `_shards`, `hits.total` (`gte` once over `track_total_hits`, absent for
  `false`), `max_score` (null when sorted by field without `track_scores`, or when `size` is 0), and per hit
  `_index`, `_id`, `_score`, `_source` (filtered), `sort` (unless the sort is only `_score`). `from + size` over
  10 000 is OpenSearch's result window error.
- **Errors.** Body errors are OpenSearch's `parsing_exception`, `x_content_parse_exception` and
  `illegal_argument_exception` with its wording and positions, as the oracle transcripts record them. A failure on
  a shard (a value a field cannot hold, an unmapped sort field, the result window, a `search_after` that does not
  fit the sort) is wrapped as `search_phase_execution_exception` "all shards failed", `phase: query`,
  `grouped: true`, with one `failed_shards` entry whose `reason` is the shard's error; the HTTP status is the
  shard error's.

## Divergences

- **A body that is not JSON** gets `json_parse_exception` with Edgewit's own message. OpenSearch copies its Jackson
  parser's message, which names Java internals. An Edgewit e2e test pins this.
- **Filtered `_source` keys come out sorted.** OpenSearch keeps the document's key order when it filters. An
  unfiltered `_source` is the document exactly as written.
- **`failed_shards[].node` is `edgewit`**, the node id every Edgewit response uses, not a random node id.

## Consequences

- Upgrading from M4 rebuilds every index once at startup; recovery waits for it (`cluster_block_exception` until
  done), and a large index takes as long as a `_bulk` load of the same documents.
- Column scans cost a pass over the field's column per segment and query. If that shows up in profiles, numeric
  `range` and `term` can move to tantivy's range queries on the same fast fields without a schema change.
- Aggregations (M6) read the same `_fields` columns.

## Amendment: how large a query may be (3.47.0)

OpenSearch refuses a `bool` of more than `indices.query.bool.max_clause_count` clauses (1024), a `match` or a query
string of more words, and a `terms` query of more than `index.max_terms_count` values (65,536). Edgewit accepted them.
It now refuses them with OpenSearch's reasons, and both settings can be changed.

- (ADR 0114 counts the whole query too.) The clauses are counted per `bool`, as Lucene's `BooleanQuery.Builder` counts them. Lucene also counts the clauses of
  the whole rewritten query. Edgewit does not: the count depends on how Lucene rewrites each query, and a count that is
  only close would refuse queries OpenSearch runs.
- A client that sends more than the limits gets a 400 where it got an answer before; raising the setting restores it.
