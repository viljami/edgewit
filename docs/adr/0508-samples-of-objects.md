# 0508: Samples of objects, and what is significant in them

- Date: 2027-01-02
- Extends: [ADR 0117](0117-nested-queries.md) and [ADR 0217](0217-samples-and-what-is-significant-in-them.md)

## Context

`significant_terms`, `significant_text`, `sampler` and `diversified_sampler` were a 400 under `nested` and `reverse_nested`. Two things were missing. The background of `significant_terms` is a count over the whole index, in which
OpenSearch has each object as a document of its own. And a sampler runs the aggregations inside it at the end, when the objects that a block of documents had in memory are gone.

## Decision

- **The background is counted by aggregations.** For each `nested` field a shard runs a `nested` with the `background_filter` and the wanted values inside, over all documents that may show. This uses the columns of objects where they
  tell enough, as any other aggregation does.
- **The same holds outside of `nested`.** In an index with `nested` fields `bg_count` is now the number of documents and objects, as in OpenSearch. Scores change with it; they now equal OpenSearch's.
- **A sampler knows an object by its document and its place among the objects there.** At the end it reads the objects of the chosen documents once more and gives only the chosen ones to the aggregations inside.
- **An object has the score of its document.** Among equals the first one wins.
- **`significant_text` finds no words in objects,** because they have no `_source` of their own. OpenSearch answers with an empty list too. After `reverse_nested`, and outside of `nested`, it reads the documents.

## Differences that stay

- Objects of deleted documents are not in the background; OpenSearch counts them until they are merged away.

## Consequences

- `significant_terms` in an index with `nested` fields also counts the objects of the index, for which a shard takes longer than before.
- Only `top_hits` under `variable_width_histogram` is left of the aggregations that one of the other cannot hold.
