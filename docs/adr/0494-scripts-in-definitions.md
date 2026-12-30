# 0494: Scripts in similarities, token filters and intervals

- Date: 2026-12-30
- Changes: [ADR 0140](0140-custom-analyzers.md), which refused the filters `condition` and `predicate_token_filter`, [ADR 0245](0245-intervals.md), which refused the `script`
  filter, and [ADR 0272](0272-similarities.md), which refused `type: scripted`

## Context

Painless ran in writes, searches and aggregations. Three places were left where OpenSearch asks a script about words: how much one weighs, whether a filter of an analyzer takes
it, and whether a place in a text counts.

## Decision

- **`type: scripted` in `index.similarity`** (contexts `similarity`, `similarity_weight`): `script` gives the score of a word in a text from `query`, `field`, `term` and `doc`, and
  `weight_script`, which runs once for a word, the part that is the same for all texts. As in OpenSearch, the script is tried when the index is created: scores below 0, those that fall
  when a word is there more often, and those that rise with the length of the text are a 400 with the numbers that led to it.
- **`predicate_token_filter` and `condition`** (context `analysis`) in `index.analysis` and `_analyze`: `token` has the word's text, places, type and whether it is a keyword. `condition` hands
  each row of chosen words to its filters as if it were a text of its own, as Lucene's `ConditionalTokenFilter` does, so a `shingle` never joins two rows, and a `limit` that ends a
  row ends the text.
- **The `script` filter of `intervals`** (context `interval`): `interval` has `start`, `end` and `gaps`. Stored scripts work here.
- **A text whose script fails is refused**: a document with a 400, before it is written, and a query likewise.
- **The scripts of one text have 10 seconds together**, so a slow script cannot hold a shard for hours by the number of words. In a search, `timeout` and cancelling are looked at after each
  run.

## Users who may not see everything

A query meets documents that a role hides before the role's own query takes them out. The script of `intervals` is not asked about those, so its errors tell nothing of
them. On `nested` objects it is a 403 for such a user, as in ADR 0488. The numbers of a similarity count all documents, as BM25's do.

## Differences that stay

- **A stored script in a similarity is refused.** OpenSearch takes one, and keeps the text that it had when a node opened the index, so two nodes can score differently.
- `concatenate_graph` in a `condition` is refused. OpenSearch takes it, and makes an empty word at position −1.
- A `condition` that names itself is a 400, as a `multiplexer` is (ADR 0147). An OpenSearch node ends.
- `token.term` in a `def` has the methods of a `CharSequence`. OpenSearch finds none there, only on `token.term` itself.
- `field.sumDocFreq` of a field in `nested` objects counts a word once for each document.

## Not chosen

- **Running a similarity's script on blocks of documents**: the script sees one text at a time, and the bounds that let BM25 skip blocks do not hold for a formula that nobody knows. Such a
  field is scored document by document, as in OpenSearch.
- **Keeping the answer of `token` scripts by word**: a script may look at the position too.
