# 0274. Text in nested objects by position

Status: accepted. Spec §6. Extends ADR 0219.

## Context

ADR 0219 answers `nested` queries from columns, except for text: a column does not know which object a word is in, so Edgewit read the objects of each candidate from `_source`. On 200,000 documents of one to nine objects, `match` with `range` on 66,916 matches took 4.8 seconds. OpenSearch 3.10.1, which stores each object as a document, took 13 ms.

## Decision

- **A word's position tells its object.** The index keeps one list of positions per word and document, over the texts of all its objects in the order of `_source`. Two new columns per text field of a `nested` field tell, for each object, how many positions its texts take and how many words they have. Position 17 is in the second object when the first takes 12.
- **Each object is scored apart.** The words, their count and the length of the object give BM25 as an index of objects would. A phrase must lie in one object, and may span two texts of it. An object stays a bit in a mask, so `bool` joins text and other conditions as before.
- **Sums are rounded as Lucene does:** `must` and `should` apart, with the clauses of inner `bool`s and the words of a `match` taken into the `bool` around them.
- **Only additions on disk.** The columns are in documents written from this version on. Older documents, and those that other nodes wrote before their update, have none and are read from `_source`, each on its own. Nothing has to be written again; `_update_by_query` without a query makes old documents fast.
- **`_source` is still read** for documents with more than 64 objects, `nested` fields inside `nested` fields, a value beside the objects (`"items.name"` next to `"items"`), and fields with `index_options: docs`. So it is for queries other than `match`, `match_phrase` and `term` on text, such as `prefix` or `match_phrase_prefix`.
- **Scored text on small shards keeps the old way.** On a shard of at most 10,000 documents and 100,000 objects, scores count words over all objects, which means reading them all (ADR 0117). A `filter` needs no score and takes the new way.

## How it was compared

- 400 random queries in five score modes on 150 documents with missing, empty and double texts: the same documents and scores as from `_source` (`search/nested/tests/by_object.rs`).
- 14 queries on 200,000 documents: the same totals, order, scores and inner hits as version 19.11.0; the same totals as OpenSearch.
- An index written by 19.11.0 gives the same answers.

## Consequences

200,000 documents of one to nine objects with 2 to 15 words each, one shard, the median of five searches in milliseconds (one for the version before):

| Query on one object | Matches | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|---|
| `match` and `range` | 66,916 | 13 | 4,844 | 110 |
| `match`, two words | 145,506 | 14 | 5,249 | 98 |
| `match`, both words | 46,307 | 10 | 3,900 | 84 |
| `match_phrase` | 6,492 | 14 | 424 | 23 |
| `match` and `must_not` | 59,210 | 8 | 6,227 | 152 |
| `match`, one rare word | 64 | 3 | 11 | 5 |

The index takes 7% more disk (35.6 instead of 33.3 MB; OpenSearch 51.2 MB), and as long to write.
