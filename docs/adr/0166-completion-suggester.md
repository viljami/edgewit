# 0166. Texts that start with what was typed: the completion suggester

Status: accepted. Spec §4 (field types) and §5 (search body). Builds on ADRs 0040 and 0164.

## Context

A search box that completes what is typed asks at every key. OpenSearch answers from a field of its own type,
`completion`: a transducer (FST) for each segment that leads from the first letters to the texts with the highest
weights. tantivy has a term dictionary and nowhere to keep another structure in a segment.

## Decision

- **A text is one term of the dictionary:** its words on one line, 8 hex digits of its weight, and the text as it was
  sent. A prefix is a range of terms. Deletes, merges, replication and snapshots work as for any field, and the format
  on disk stays as it is.
- **The words go on a line as in Lucene:** separators and the places of removed words are kept or left out
  (`preserve_separators`, `preserve_position_increments`), `max_input_length` counts UTF-16 units, and an analyzer that
  gives several words for one place gives several lines, at most 1,000 for a text.
- **All matching terms are read, and the best kept in a heap.** Lucene stops at the best ones, since its transducer is
  ordered by weight. On 500,000 texts in one segment (median of 25 requests, 10 options, OpenSearch 3.10.1 on the same
  machine):

  | Asked for | Edgewit | OpenSearch |
  |---|---|---|
  | One letter | 44 ms | 6.9 ms |
  | Two letters | 9.4 ms | 5.4 ms |
  | Three letters | 1.7 ms | 5.2 ms |
  | A word | 0.9 ms | 3.6 ms |
  | Three letters, `fuzzy` | 16 ms | 2.3 ms |
  | Two words, `fuzziness: 2` | 1.2 ms | 6.3 ms |
  | `regex` of two letters and `.*a` | 690 ms | 12 ms |

  The index takes 68 MB, and 136 MB in OpenSearch.
- **A shard sends the texts, and the documents of the best ones follow.** They travel as one more kind of aggregation
  state, so that the message between nodes keeps its shape.
- **`suggest` stays refused for a user whose roles hide documents,** as in ADR 0164. For other users the `_source` of an
  option is filtered and masked as that of a hit.
- **A context goes in front of the words:** a text has a term for each of its contexts, as in Lucene, so a category or a
  place is a range of terms too. A place is its geohash. The contexts of an option come from its document, whose terms
  are made again.
- **Contexts from a field that a role hides or masks are refused** with a 403: they would show its values.

## Consequences

- A `size` of 10 costs as much as one of 1,000, and a prefix of one letter as much as there are texts that start with it.
- In a rolling upgrade, a node of an earlier release cannot open an index with a `completion` field.
- Divergences:
  - Edgewit gives as many options as `size` asks for. OpenSearch gives fewer when documents have several texts that
    match, or an analyzer gives several lines (73 of 6,000 random requests). The other 5,927 were the same.
  - With `skip_duplicates`, two documents with the same text and the weights 0 and 1 have the same score for a `fuzzy`
    prefix. OpenSearch shows the one with weight 1, Edgewit the older one.
  - `term`, `terms` and `match` on a `completion` field find whole texts and score 1; OpenSearch scores them by BM25.
  - An option lists every context of its document that was asked for. OpenSearch lists fewer when it stops early (235 of
    5,500 random requests with contexts). One more had two documents with the same text and score in the other order; the
    rest were the same.
  - A context without a value, or a place without a point, is a 400; OpenSearch answers 500.
  - The error for a change of `contexts` shows them as JSON, where OpenSearch shows the names of its Java objects.
  - `max_determinized_states` is checked and changes nothing: no automaton is built from the expression.
