# 0117. `nested` queries match within one object

Status: accepted. Spec §4 (mappings) and §5 (search). Replaces the `nested` part of ADR 0028.

## Context

A `nested` field is there so that conditions hold on one object: an order with one red shirt and one blue hat is no order
with a red hat. Edgewit indexed the objects' values as the document's own and ran the inner query on the whole document,
so it found that order. `score_mode`, `ignore_unmapped` and `inner_hits` were accepted and ignored.

OpenSearch keeps each object as a hidden document beside its parent. That would change what is on disk, in the write-ahead
log's replay and in snapshots, and every count and scan would have to skip the hidden documents.

## Decision

Storage stays as it is, and a `nested` query is answered in two steps (`search::nested`):

- **Candidates.** The inner query runs on the shard without its `must_not` clauses. A document that one object matches is
  always among what it finds: negations are the only clauses that values of other objects can make fail. An inner query
  that only excludes gives every document. The required clauses around the `nested` query (`must` and `filter` of each
  `bool` it is in, an alias filter, a user's document-level security) narrow the candidates too.
- **Verification.** The candidates' objects are read from `_source` into a tantivy index in memory, one document each,
  with the shard's schema and the values the mappings give them, and the inner query runs there. So every query means the
  same on an object as on a document, and `nested` in `nested` is the same step again, on the objects. Objects come in
  batches of 20,000, whose memory counts towards the request circuit breaker (ADR 0103), and the search's `timeout`
  (ADR 0115) is looked at between documents.
- **Scores.** `score_mode` joins the objects' scores as Lucene's `ToParentBlockJoinQuery` does. Text scores with
  statistics over all objects in OpenSearch. Edgewit reads all of them when the shard has at most 10,000 documents and
  their objects are at most 100,000, and then scores the same. On a larger shard text scores with the shard's own
  statistics, in which a document counts once.
- **`inner_hits`** are found again for the documents a response shows, by the same verification, so a search without them
  pays nothing.
- **Aggregations.** `nested` and `reverse_nested` run as the documents are collected, a block of 1,024 at a time: the
  block's objects are read into an index in memory, with only the fields the aggregations inside read, and those collect
  the objects as they collect documents. `reverse_nested` collects each bucket's objects of a block at once, so that it
  counts a document once however many of its objects are there. A shard's state of either is that of a `range` with one
  bucket, so what nodes send each other does not change.

## Consequences

- Nothing changes on disk, between nodes or in snapshots, and indices of older releases answer right at once.
- A search that used `nested` to match over several objects finds fewer documents now.
- The time grows with the candidates: a selective query stays fast, and one that most documents may match reads most of the
  shard. Hidden documents, or an index of the objects, would make that fast at the cost of a new format. The numbers are in
  the pull request.
- Outside `nested`, a query on a field of the objects still matches the document, where OpenSearch matches nothing (until ADR 0241).
