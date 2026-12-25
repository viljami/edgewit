# 0276. Words of nested objects, counted by object

Status: accepted. Spec §6. Extends ADR 0274, replaces the statistics of ADR 0117 where documents tell their objects apart.

## Context

BM25 weighs a word by how many documents have it. OpenSearch stores each `nested` object as a document, so there it is how many objects do. Edgewit read all objects to count them, on shards of at most 10,000 documents and 100,000 objects. On larger ones it counted documents instead. Scores were up to 80% off OpenSearch's on 200,000 documents, and hits came in another order.

## Decision

- **Positions tell how many objects have a word,** as they tell which ones match (ADR 0274). A document that has the word once counts one object. For others, the positions are laid over the objects.
- **Counted when a search first asks** for a word in a segment, then remembered: up to 16,384 counts a node, before all are forgotten. The commonest word of 1,000,899 objects took 55 ms once.
- **All or none.** If one document of a searched shard does not tell its objects apart, the scores go by the rules of ADR 0117. That holds for documents written before 19.13, objects inside objects, `index_options: docs`, and a query that also scores a `boolean`.
- **Objects past the 64th are kept too.** 19.13 left out where the objects of such a document are. It is still read from `_source`, but its words count.
- **Small shards take the fast way as well,** as nothing needs all objects any more.

## How it was compared

- 13 queries on 200,000 documents with 1,000,899 objects, in four score modes: the same hits, in the same order, with the same scores as OpenSearch 3.10.1 to the last digit.
- 240 random queries on nested objects, and on the same objects as documents of their own (`search/nested/tests/by_object.rs`).

## Consequences

- Scores of text in `nested` objects change on shards of more than 10,000 documents, once all their documents were written by 19.13 or later. A `min_score` chosen by the old ones may need another look.
- With `dfs_query_then_fetch`, objects are counted over all shards.
