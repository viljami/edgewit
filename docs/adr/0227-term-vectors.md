# 0227. Term vectors

Status: accepted. Spec §4 (term vectors).

## Context

`_termvectors` lists the words of one document as they were indexed: how often each occurs, where, and in how many documents. People
use it to see why a search misses, and to find the words that set a document apart. `_mtermvectors` does it for several documents.
OpenSearch reads the words from the index if a field has `term_vector`, and else splits the text again.

## Decision

- **Edgewit always splits the text again.** It stores no term vectors, so an index stays as small as it is and the mapping's
  `term_vector` changes nothing but the answer's shape: a field shows positions and offsets when OpenSearch would. The places after
  a value without words, and between the values of a list, follow Lucene's `MemoryIndex`, which OpenSearch uses for this.
- **Counts come from the shard's segments,** deleted documents included until a merge, as in Lucene. They are the ones the phrase
  suggester has cached (ADR 0164).
- **`filter` picks its words with Lucene's priority queue,** because which of several words with equal scores stays depends on it.
  The queue is now shared with the phrase highlighter.
- **A layer sends each document to its node.** `_mtermvectors`, and `_termvectors` whose document is in the body, become one
  `GET /{index}/_termvectors/{id}` for each document, eight at a time. So routing, a cluster, and the permission on every index work as for
  one document. OpenSearch's own names for the permissions are kept: `indices:data/read/tv` and `indices:data/read/mtv`.
- **Refused when a role restricts the index,** as `_explain` is. The counts are those of all documents, and would tell a user that a
  hidden document has a word.

## Divergences

- A version that differs is a 409 and an unusable `doc` a 400. OpenSearch answers 500 to both.
- `filter`, `per_field_analyzer` or `doc` that is no object, and `max_num_terms` below 1, are a 400. On OpenSearch 3.10.1 the first two never
  answer and keep a thread busy.
- An `_index` or `_id` in the body that differs from the path is a 400.
- A word of `doc` that the index lacks counts as in one document when `filter` scores it.
- Payloads are never shown, because Edgewit keeps none. `wildcard` fields are left out.

## Checked

26 compat tests recorded on OpenSearch 3.10.1: the words of 20 kinds of fields, other analyzers, documents in the request, `filter`,
several documents, and what is refused. A cluster test compares the answers of every node for documents on five shards.
