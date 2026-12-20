# 0009. Aggregations: Edgewit's own collectors on the indexed fields

Status: accepted (M6). Spec §5 v1 aggregations.

## Decision

- **Edgewit computes aggregations itself, not with tantivy's.** Spec §5 suggests passing requests to tantivy's
  aggregation framework and adjusting the response. The oracle transcripts showed that adjusting would be most of
  the work, and some of it impossible: tantivy's `date_histogram` reads only `date` columns (Edgewit stores dates as
  `i64` millis in `_fields`, ADR 0008) and has no `calendar_interval` months, quarters or years; its percentiles use
  DDSketch, OpenSearch's use t-digest; its cardinality uses HyperLogLog; its response shapes differ in keys,
  `*_as_string`, empty buckets and number types. Edgewit's own code over the same `_fields` columns is about as long
  as the adjustments would be, and it matches the oracle exactly.
- **Where it lives.** `edgewit-core::aggs`: `request` and `body` parse the tree with OpenSearch's errors and
  positions; `plan` resolves it against each shard's mappings (shard-time errors); `values` reads typed values from
  the `_fields` columns; `state` collects; `render` writes the response; `calendar` rounds dates; `tdigest` ports
  t-digest 3.3's `MergingDigest`. `search::search` runs a `Matching` collector next to the hits collector and feeds
  each shard's matching documents to its states, then a `Reduction` merges the shards in index order. (Since ADR
  0031, `Aggregating` feeds the states as the query matches, a block at a time, without the list.)
- **Rounding as OpenSearch rounds.** Sums, averages and stats use Kahan summation per shard and again over the
  shards' sums (`CompensatedSum`). Percentiles add every value to a `MergingDigest` of compression 100 per shard; the
  reduction adds each shard's centroids into a fresh digest, as `AbstractInternalTDigestPercentiles.reduce` does, so
  interpolated percentiles are bit for bit OpenSearch's (checked on 200 values).
- **Shapes.** Metrics on dates and booleans add `*_as_string` (a boolean's `stats` shows JSON booleans, as
  OpenSearch does). `terms` order by count, key or a nested metric (`name` or `name.stat`), ties by key, a metric
  without a value last; `sum_other_doc_count` counts buckets past `size`. `histogram` and `date_histogram` fill
  empty buckets between the first and last key and to `extended_bounds` when `min_doc_count` is 0; weeks start on
  Monday, all in UTC. `range` sorts by `from` then `to` and names unnamed ranges `from-to` with `*` for an open end.
  A search with `size: 0` and aggregations reports `terminated_early: true`, as OpenSearch does.
- **Errors.** A wrong body is OpenSearch's `parsing_exception` or `x_content_parse_exception` at its position. A
  field type an aggregation cannot read, a missing interval or range list, and an order on a missing aggregation are
  shard failures (`search_phase_execution_exception`); the last is `aggregation_execution_exception`, 500. A metric
  with nested aggregations is `aggregation_initialization_exception`, 500.

## Divergences

- ~~**`cardinality` is exact.**~~ Superseded by ADR 0020: `cardinality` is exact up to its `precision_threshold`
  and estimated from a fixed-size sketch past it, as in OpenSearch.
- **`terms` counts are exact across indices.** OpenSearch truncates each shard's list to `shard_size` before
  reducing, so a search over several indices may miss counts and reports `doc_count_error_upper_bound`. Edgewit
  keeps every bucket until the end, so the error is always 0. One index is one shard, so a single index behaves as
  OpenSearch does.
- **No `script`, `time_zone`, `offset` on `date_histogram`, or other aggregation types** yet; they return
  OpenSearch's unknown-field or unknown-type errors.

## Consequences

- Memory grows with the number of buckets and distinct values, and with the matching documents (a list of ids per
  segment, 4 bytes each), not with the index size.
- Aggregations read one column per field and document; an edge node's index sizes keep this within a request's
  time.

## Revisited (#124, 3.11)

The question was whether to keep tantivy at all, now that Edgewit computes aggregations itself. The answer: keep
tantivy as the index, keep the aggregations Edgewit's own.

- **What Edgewit uses tantivy for.** The storage engine only: segments, the inverted index and its postings, the
  columnar `_fields` the aggregations read, the document store, the writer, merges and memory-mapped files. Scoring
  (BM25 as Lucene computes it, the `bool` rewrite), query parsing, aggregations and their responses are Edgewit's
  own. Nothing calls tantivy's aggregation framework or its query parser.
- **Why not remove it.** Replacing it means writing a storage engine: postings compression, skip data, a columnar
  format, segment merges and crash-safe commits. tantivy and its sub-crates are about 125,000 lines, maintained, and
  well tested; Edgewit's own code is about 73,000. The parts where tantivy diverged from OpenSearch were above the
  storage layer, and Edgewit already owns those.
- **Why keep the aggregations Edgewit's own.** The reasons above still hold (calendar intervals, t-digest, HLL++,
  response shapes), and the code has grown to about 5,600 lines across many more aggregation types, pipelines and
  `composite`, all checked against the OpenSearch oracle. Speed is not a reason to move: on a Raspberry Pi 5,
  `terms` → `date_histogram` → `avg`/`min`/`max` reads 7 to 8 million documents a second (Ruuvi Home Lite's
  findings), and ADR 0031 feeds the states as the query matches.
- **When to revisit.** If a future tantivy stores something Edgewit needs in a format Edgewit cannot read through
  its public API, or if the storage engine itself becomes the bottleneck on an edge device.
