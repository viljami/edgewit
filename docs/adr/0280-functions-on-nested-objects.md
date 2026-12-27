# 0280. Functions on nested objects, and patterns on their texts

Status: accepted. Spec §6. Extends ADR 0276 and 0279.

## Context

After ADR 0279, three kinds of query on `nested` objects still read every candidate from `_source`: `function_score` (1,020 ms for 42,013 documents, OpenSearch 6), patterns on text (480 ms, OpenSearch 3) and `match_phrase_prefix` (3,100 ms, OpenSearch 6). Each of them needs only values, or words with their positions, which columns and positions tell by object.

## Decision

- **A function reads the values of whatever is scored.** `field_value_factor`, the decays and `random_score` on a field open their column through `Values`, which stands for the documents of a segment or for the objects of one `nested` field. The formulas are the same code for both. A `function_score` with `min_score` is left to `_source`, because its scores decide what matches; so is a `random_score` by `_id`.
- **`boosting`** is scored from its two queries, with the arithmetic of the search on documents.
- **A pattern on text is a query for any of the words it finds,** up to 1,024 of them. Positions tell in which objects these are (ADR 0274). More words, or a `rewrite` that keeps some of them, are left to `_source`.
- **`match_phrase_prefix` and `fuzzy` take the words of the whole shard,** as OpenSearch does. Before, the start of a word stood for the first 50 words of the objects that were read, so one query found 30,151 documents where OpenSearch finds 30,128. `fuzzy` scores by how many objects have a word, as `match` does since ADR 0276.

## How it was compared

- Eleven ways to score and thirty queries, alone and in a `bool`, on random documents, against reading `_source` (`search/nested/tests/functions.rs`, `patterns.rs`).
- Compat tests recorded on OpenSearch 3.10.1 (`nested_query/functions.rs`, `patterns.rs`), with scores and errors.
- The queries below find the same number of documents as OpenSearch, and their first three have the same scores to the last digit.

## Consequences

200,000 documents with 1,000,899 objects, one shard, one segment, in ms:

| Query | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| `function_score` with `field_value_factor`, 42,013 documents | 6 | 1,020 | 28 |
| `function_score` with `gauss`, all documents | 101 | | 166 |
| `prefix` on text, and `range` | 3 | 480 | 16 |
| `match_phrase_prefix`, and `range` | 4 | 3,100 | 196 |
| `fuzzy` on text, and `range`, 93,785 documents | 12 | | 216 |

- A phrase whose last word may be one of 50 compares the positions of all of them in each candidate, which takes most of its 196 ms.
