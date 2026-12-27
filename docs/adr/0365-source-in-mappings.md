# 0365. `_source` in mappings

Status: accepted. Spec §3 (mappings). Amends ADR 0200.

## Context

A mapping can say with `_source` which fields of a document requests see: `excludes`, `includes`, or none at all with `"enabled": false`. The usual
cases are a vector of 768 numbers that nobody reads back, and a long text that is only searched. Edgewit refused all three.

OpenSearch leaves the fields out of what it stores, so they save disk. Its shards copy each other's segments, and `nested` queries read columns.
Edgewit's replicas copy documents, and `_shrink`, `nested` queries and aggregations, completion suggesters and the percolator read them from the shard.

## Decision

- **The shard keeps the whole document, and requests see what the mapping shows.** Copies, resizes and everything a search computes read the whole
  one. Answers have the cut one, in every place where OpenSearch reads `_source`:
  - `_source`, `fields`, `inner_hits`, `top_hits`, `GET`, `_mget`, `_source/{id}`;
  - `_update` and `_update_by_query`, which write the document without the fields that they do not see, and `_reindex`;
  - lookups of another document (`terms`, `geo_shape`, `more_like_this`, `percolate`).
- **`docvalue_fields`, sorting and aggregations have the values left out**, as in OpenSearch, where they are columns. Highlighting and `_termvectors`
  have those of fields with `"store": true`, which OpenSearch reads from there.
- **Without `_source`**, `_update` is a 400 `document_source_missing_exception`, `_reindex` and `_update_by_query` a 400 "didn't store _source",
  `_source/{id}` a 404, and `fields` and a filtered `_source` in a search are refused, in OpenSearch's words.
- **An index takes one `_source` and keeps it.** An index without one can get one later, which then holds for the documents it has too. The last
  template layer that has a `_source` gives all of it: lists are not joined.
- **A resize copies whole documents.** In a cluster the nodes say so to each other in a header, which none takes from a client.
- **An object in a list goes when `excludes` leaves nothing of it**, in a mapping and in a search. Edgewit kept an empty one.

## Consequences

- **Documented divergences.**
  - Leaving fields out saves no disk. It saves what answers carry.
  - `recovery_source_enabled` and `recovery_source_excludes` are refused: they are about a second copy of the document that Edgewit does not have.
  - An index that gets its `_source` later hides fields of older documents too. OpenSearch cuts only what is written afterwards.
  - A list expected and not given is a 400 that says so, where OpenSearch shows an error of Java's.
  - The change feed and followers of an index get whole documents, so a copy finds what its leader finds.
- It is no protection. A user who may search the index finds documents by the left-out fields and reads their values from `docvalue_fields`. Hide
  fields with field-level security.
- An older node in a rolling upgrade shows whole documents.
