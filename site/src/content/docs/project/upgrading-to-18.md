---
title: Upgrading to 18.0
description: Edgewit 18.0 reads the rewrite methods in every query, and refuses 1M as a length of time and pages that a composite cannot start.
---

Edgewit 18.0 [ranks by parts of words](../../guides/ranking-by-parts-of-words/). `query_string` had accepted `rewrite` without reading it, so a saved
search with that parameter may answer differently now, `1M` is no length of time, and a `composite` refuses an `after` that it cannot read. Nothing changes on disk, and no index needs a
reindex. A client that also works with OpenSearch needs no change.

| Request | 17.x | 18.0 |
|---|---|---|
| `query_string` with `"rewrite": "top_terms_10"` | every document that a pattern finds, each scoring 1 | documents with the first 10 words that it finds, scored |
| `query_string` with `"rewrite": "x"`, or `match` with `"fuzzy_rewrite": "x"` and no `fuzziness` | the parameter had no effect | 400 `Failed to parse rewrite_method [x]` |
| `1M` as a length of time, such as `scroll=1M` or `"max_age": "1M"` | one minute | 400 `unit is missing or unrecognized` |
| `composite` with an `after` that its source cannot read, such as `"x"` for a number | the first page again, or no buckets | 400 |
| `composite` with a `date_histogram` and `format: dd.MM.yyyy` | buckets and pages in the order of the letters | in the order of the dates |

## What to do

- **`rewrite` in a `query_string`:** remove it to keep the answers of 17.x.
- **`1M`:** write `1m` for a minute and `30d` for a month. `calendar_interval: 1M` in a `date_histogram` is a month, as before. Policies of index
  and snapshot management that were saved with `1M` keep it as one minute.
- **`after` of a `composite`:** send the `after_key` of the page before, unchanged.

`fuzzy` on a [`match_only_text`](../../guides/mappings/) field scores a word the same however often a document repeats it, as OpenSearch does.

## In a cluster

Upgrade one node at a time, as always. Until every node runs 18.0, a node of 17.x refuses the new `rewrite` methods for the shards that it holds.
