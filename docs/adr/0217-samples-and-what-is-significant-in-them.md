# 0217. Samples, and what is significant in them

- Status: Accepted
- Date: 2026-12-23
- Changed by [ADR 0508](0508-samples-of-objects.md): all four work on objects, and the background counts objects too

## Context

`terms` shows the values most documents of a bucket have. `significant_terms` shows those that are more common there than
in the rest of the index, and `significant_text` does it for the words of a text. Both are used inside a `sampler` or a
`diversified_sampler`, which pass on only the documents with the best scores. All four were a 400 in Edgewit. Of
OpenSearch's bucket aggregations only `children` and `parent` are missing now, which need a `join` field.

## Decision

- **A sample is taken when the search has run.** A shard keeps where a bucket's best `shard_size` documents are. When all
  are known, it runs the aggregations inside on them, as on the documents of a query. Of equal scores, the document that was
  written first is the better one, as in OpenSearch.
- **Only buckets that can be shown get a sample.** Under a `terms` by document count, a shard looks at the samples of its
  first `size * 10` buckets, and of at least 1,000. OpenSearch does it for `size * 1.5 + 10`, and leaves the documents of the
  others out of the counts too.
- **The background is counted after the search.** A shard looks up how many documents have each value: in the index of
  terms, or by reading the documents when there is a `background_filter`, a role's filter or a type without terms. It
  sends its `shard_size` best values with their counts, and the coordinating node scores the sums. A shard joins the
  buckets of a `variable_width_histogram` before that, so that a joined bucket counts the background once.
- **Every heuristic of OpenSearch**: `jlh`, `mutual_information`, `chi_square`, `gnd`, `percentage` and `script_heuristic`,
  whose script takes what pipeline aggregations do (ADR 0148).
- **`significant_text` reads `_source`** and analyzes it again with the field's analyzer. `filter_duplicate_text` leaves out
  runs of six words that an earlier document of the shard had, by OpenSearch's hash of them.
- **What a user may not see is not counted.** The background of `significant_terms` and `significant_text` has only the
  documents that the user's role and the alias let through. A masked field is a 403 as the `field`; as one of the
  `source_fields` its words are those of the mask.
- 130 requests with `significant_terms`, 96 with samplers and 100 with `significant_text` were sent to both, on one shard
  and on three. 291 of 326 answers are the same; the others are below.

## Divergences

- `significant_terms`, `significant_text` and the samplers are a 400 inside `nested` and `reverse_nested`, and so is
  `top_hits` inside a sampler.
- `doc_count` and `bg_count` count documents. OpenSearch counts the hidden documents of `nested` objects in the background.
- Values with equal scores come in the order of the values. In OpenSearch their order is not defined.
- OpenSearch answers with a 500 where Edgewit has a result: a date field with a `format` of its own, `missing` on a
  `keyword` or an unmapped field, and `significant_text` on a field that no index maps, which finds no words.
  `shard_size: 0` of a `diversified_sampler` is a 500 there, and a 400 here.
- `significant_text` on a number or on `_id` is a 400 that says the field has no analyzer.
- `script` in a `diversified_sampler` is a 400.
- Inside a `variable_width_histogram`, the counts of each value are those of the bucket's documents. OpenSearch counts some
  in the wrong bucket (ADR 0216).

## Consequences

- What nodes send each other gets one new kind of partial result, at the end of the list. Nodes of an older version refuse
  the aggregations before that.
- The median of up to nine searches over 200,000 documents on one shard, in milliseconds, on the same shared 4-core
  machine. `k` has 20 values, `u` 110,000; the query matches 20,000 documents, that of the samples about 100,000:

  | Aggregation | OpenSearch 3.10.1 | Edgewit |
  |---|---|---|
  | `significant_terms` on `k` | 2 | 2 |
  | on `u` | 58 | 146 |
  | on `u`, with a `background_filter` | 399 | 915 |
  | on `u`, in each `k` | 83 | 151 |
  | `significant_text` in a `sampler` of 200 | 35 | 25 |
  | the same with `filter_duplicate_text` | 38 | 26 |
  | `significant_text` of 20,000 documents | 184 | 272 |
  | `terms` in a `sampler` of 1,000 | 9 | 16 |
  | `terms` in a `diversified_sampler` of 1,000 on `u` | 11 | 77 |
  | a `sampler` in each `k` | 5 | 26 |

- `significant_text` without a sampler reads every document that matches. The guide shows it inside one.
