# 0233. `rank_feature` and `rank_features`

Status: accepted. Spec §4 (mappings, queries).

## Context

`rank_feature` holds a number such as clicks, `rank_features` an object of them, and the query `rank_feature` turns one into a score.
Lucene stores the number in place of how often a word occurs: 17 bits, the upper half of a `float`.

## Decision

- **One column of whole numbers per field, and per name in a `rank_features` object.** It holds Lucene's 17 bits, so every score is
  OpenSearch's to the last digit. Tantivy cannot write a chosen word frequency.
- **A number of which less is better is kept as its inverse**, as in Lucene.
- **The default pivot is computed per query**, from the column of every segment: the mean of the kept bits, cut to a whole number.
  Inside `nested` it counts all objects of the shard, whatever the filter around it.
- **Two types of their own**, appended to `FieldType`: no other type is close enough for a marker, since nearly every query, sort and
  aggregation refuses them.

## Checked

8 compat tests, recorded on OpenSearch 3.10.1: parameters, documents that fit and do not, 34 functions and fields, 21 bad queries,
combinations with other queries, explanations and updates of the mapping.

On a million documents, one shard and one segment, the best of 5 runs in ms, with `track_total_hits` on and off:

| Query | Edgewit | OpenSearch 3.10.1 |
|---|---|---|
| default pivot | 33 / 22 | 14 / 4 |
| `saturation` with `pivot` | 29 / 19 | 11 / 2 |
| `log` | 33 / 22 | 18 / 2 |
| `sigmoid` | 51 / 40 | 27 / 2 |
| `match` with `rank_feature` in `should` | 6 / 5 | 4 / 9 |

## Consequences

- A query of `rank_feature` alone reads the whole column, where Lucene skips blocks that cannot reach the first page. In a `should`
  beside a `match`, the usual place, the two are about equal.
- A `rank_features` field with thousands of names makes thousands of columns.
- The remaining differences are listed in spec §4.
