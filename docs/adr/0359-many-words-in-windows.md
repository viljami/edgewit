# 0359. Many words are read in windows

Status: accepted. Spec §4, §5. Amends ADR 0031 and ADR 0220.

## Context

A `match` with 30 words, or a `fuzzy` that finds 50, asked each word for its next document at every document. On 400,000 documents of
30 words, 30 words took 55 ms where OpenSearch 3.10.1 takes 6.6. A search with `size: 0` and no aggregations read every match,
although its total only has to pass `track_total_hits`.

## Decision

- **The words of a query are read one at a time over a window of documents,** at most 4,096, as Lucene's `MaxScoreBulkScorer` does. Their
  scores add up in an array with a bit per document.
- **A window is at least 64 documents long for each word past the second,** so that bounding every word costs less than reading. A word that
  cannot lift a document over the last hit kept is not even moved to the next window.
- **A reader that takes one document after another gets stretches that double from 128 documents.** One that seeks past a stretch starts small
  again, so a filter beside the words reads little for nothing.
- **Without scores, neither the counts of words nor the lengths of texts are read.**
- **With `size: 0` a shard stops when it has counted enough,** whatever the sort.
- `GET /_script_language` and `GET /_script_context` answer from a fixed list: `mustache` for search templates, `knn` for `script_score`,
  `painless` and `expression` for the conditions and pipeline aggregations that Edgewit reads (ADR 0220 left both out).

## Checked

Medians of 31 runs in ms, on 400,000 documents of 30 words in one segment, one shard, 4 CPUs. Edgewit was built without link-time
optimization in both columns:

| Search | Before | After | OpenSearch 3.10.1 |
|---|---:|---:|---:|
| `match`, 2 words | 6.4 | 5.5 | 3.8 |
| `match`, 5 words | 12.5 | 8.7 | 7.3 |
| `match`, 10 words | 8.3 | 3.3 | 2.7 |
| `match`, 30 words | 61.0 | 9.8 | 6.5 |
| the same, `track_total_hits: true` | 92.8 | 19.5 | 8.5 |
| the same, `size: 0` | 48.1 | 0.9 | 1.1 |
| `fuzzy` with 50 words found | 53.3 | 13.0 | 4.5 |

The hits and scores are those of the scorer that skips nothing, by the core's tests over 20,000 documents with 2, 3 and 20 words. The two script
endpoints are compared with OpenSearch by the compat tests.

## Consequences

- Sums of scores are added in another order than the words have in the query. A sum of `f32` in `f64` is the same in any order unless one score is
  some hundred million times another.
- Divergence: the lists of languages and contexts are shorter than OpenSearch's; what they show of a context is the same.
