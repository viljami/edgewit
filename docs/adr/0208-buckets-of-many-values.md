# 0208. Buckets of many values

- Status: Accepted
- Date: 2026-12-24

## Context

On 200,000 documents and a keyword with 110,000 values, `cardinality` took 1,700 ms and `terms` 263 ms. OpenSearch
3.10.1 took 14 and 13. Edgewit looked up the text of every value it met and kept a bucket for each.

Buckets that overlap were slower still. 100 ranges inside the 5,050 buckets of an `adjacency_matrix` compared each value
5,050 times with 100 bounds. On the shared machines of CI such a search ran for more than five minutes.

A `range` query on a `keyword` or an `ip` read the text of every document: 570 ms for 100,000 documents, where OpenSearch
took 11.

## Decision

- **A segment is counted by number.** Tantivy numbers the texts of a segment in order. Once a `terms`, `rare_terms`,
  `significant_terms` or `cardinality` without aggregations inside has seen a sixteenth as many documents as the segment
  has texts, it counts the rest in a list by those numbers (`aggs::tally`). Only the texts found are read, in one pass over
  the dictionary, when the segment ends.
- **A block is shared out by bits.** For each range or filter, `aggs::marks` keeps a bit per document of the block of
  1,024 that is collected. A bucket above hands over its documents as bits too, so that 64 are counted at once. Ranges get
  their bits once a block's documents were asked for more than once: a single `range` costs what it did.
- **A range of texts is a range of numbers.** A segment looks up the two bounds in its dictionary (`search::column::texts`)
  and compares numbers from there on.
- **The clock is read inside a block.** 100 filters in the 5,050 buckets of a matrix kept one block busy for 46 seconds, and
  the background of `significant_terms` was counted without a look at the clock. Both now stop at the search's `timeout`
  (ADR 0115): the block is left as it is, and values without a whole background get no score.
- **`variable_width_histogram` keeps the distances between its clusters in order**, and no longer looks at every pair
  before it joins two.

## Consequences

- The best of three searches on one shard, in milliseconds, on the same shared 4-core machine. The first five rows are
  200,000 documents with 110,000 values in `u` and 20 in `k`; the others are 100,000 documents with a value each:

  | Search | OpenSearch 3.10.1 | Edgewit before | now |
  |---|---|---|---|
  | `cardinality` of `u` | 14 | 1,700 | 56 |
  | `terms` on `u` | 13 | 263 | 103 |
  | `rare_terms` on `u` | 360 | not there | 187 |
  | `cardinality` of `u` in each `k` | 26 | not measured | 202 |
  | `max` in each `u` | 17 | not measured | 284 |
  | `range` query on an `ip` | 11 | 570 | 11 |
  | `range` query on a `keyword` | 37 | 629 | 11 |
  | 100 filters in 100 filters | 2,610 | 9,400 | 300 |
  | 100 ranges in 100 ranges | 3,330 | 12,300 | 290 |
  | `variable_width_histogram` with 2,000 buckets | 5,280 | 6,000 | 60 |

- `terms` with aggregations inside still makes a bucket for each value, and OpenSearch stays ahead on fields with
  100,000 values.
- `top_hits` in each of 100 `geo_distance` rings takes 10 seconds, OpenSearch 0.6: each ring is a search of its own, and
  a `geo_distance` query reads the point of every document.
- Every aggregation in every other, 1,100 pairs, runs on a node with 512 MB in the end-to-end tests. The slowest took over
  five minutes; it is 18 seconds now, with four searches at a time.
