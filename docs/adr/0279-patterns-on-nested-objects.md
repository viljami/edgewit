# 0279. Patterns on nested objects, and queries that stand for others

Status: accepted. Spec §6. Extends ADR 0278.

## Context

Columns answered a `nested` query made of `term`, `terms`, `range`, `exists`, `match_all`, `bool` and text. Any other query in it, however simple, had Edgewit read the objects of every candidate from `_source`. That took 1 to 4 seconds on 1,000,899 objects, where OpenSearch takes up to 30 ms.

## Decision

- **Queries that stand for others are taken as those.** `query_string` and `simple_query_string` become the `bool` they are parsed into, `multi_match` the `dis_max` or `bool` of its fields, and `match` or `match_phrase` on a field that is no text a `term`. The statistics that text is scored with are chosen after that too, so that a `query_string` scores as the `match` it stands for.
- **A pattern on a `keyword` runs once over the keywords of a segment**, not over the objects. `prefix`, `wildcard`, `regexp` and a `term` that ignores case then compare numbers, as they do outside of `nested`. `fuzzy` looks for the nearest keywords of the shard, as OpenSearch does, not for those of the objects that were read.
- **`dis_max` and `match_none`** are answered and scored.
- **Errors come from the old way,** which runs without any object when columns answer. A query with an error is left to it.
- **Still read from `_source`:** a score of `fuzzy`, a pattern with a `rewrite` that keeps some of the words, patterns and `match_phrase_prefix` on text, and `function_score`.

## How it was compared

- Seventeen queries, alone and beside others in a `bool`, on 200 random documents, against reading `_source` (`search/nested/tests/patterns.rs`).
- The compat tests for `nested`, recorded on OpenSearch 3.10.1, and the queries below, which find the same documents.

## Consequences

200,000 documents with 1,000,899 objects, one shard, one segment, each query beside a `range` on the same object, in ms:

| Condition | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| `prefix` | 13 | 4,100 | 87 |
| `regexp` | 8 | 4,000 | 66 |
| `query_string` | 7 | 2,600 | 48 |
| `fuzzy` | 4 | 2,300 | 31 |
| `wildcard` | 11 | 2,200 | 45 |
| `dis_max` of two `term` | 16 | 2,100 | 49 |
| `match` on a `keyword` | 5 | 1,400 | 27 |
| `multi_match` on text | 3 | 1,000 | 20 |
| `simple_query_string` on text | 5 | 900 | 22 |
