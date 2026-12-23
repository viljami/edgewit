# 0116. `fuzziness` on the full-text queries

Status: accepted. Spec §5 (search). Builds on ADR 0011 (full text), ADR 0080 (fuzzy terms) and ADR 0114 (clauses).

## Context

`fuzziness` on `match` and `multi_match` was a 400, and `match_bool_prefix` did not exist. A search box that forgives
typing errors sends the first, one that searches while the user types sends the second.

## Decision

- **Each word is a query of its own, in one `bool`.** OpenSearch builds a `bool` with a `fuzzy` query for each word, and
  a `prefix` query for the last word of a `match_bool_prefix`. `search::by_word` writes that `bool` in Edgewit's own
  queries, and everything that reads a `match` reads it instead: scoring, the clause limit, a `bool` that takes its
  clauses in, `_validate/query`. A `match` without these parameters runs as before.
- **An automaton finds the terms.** `fuzzy` read every term after the shared prefix and measured its distance. With a
  fuzzy query for each word that is too slow, so tantivy's Levenshtein automaton walks the term dictionary and skips
  what cannot match. A word of more than 64 characters after its prefix is still compared with each term, since the
  automaton's memory grows with the word.
- **Memory is bounded.** While it looks, a word keeps no more than twice `max_expansions` terms, and that is at most
  the clause limit, as in Lucene.
- **Each term a word finds is a clause** of the limit of ADR 0114. The same term found by two words counts twice.
- **A `prefix_length` as long as the word** asks for terms that start with it, as Lucene 10 does, not for the word alone.
  A term shorter than its edits ranks last and scores 0.
- **Bad values have OpenSearch's errors,** in `fuzzy` and `query_string` too, where a `prefix_length` or
  `max_expansions` that is no number was taken for the default.

## How close it is

1,700 random queries (`match`, `match_bool_prefix` and `multi_match`, one to four words, alone and in a `bool`) and 300
on 200,000 distinct terms gave the same documents and scores as OpenSearch 3.10.1. On a million distinct terms, a word
with two edits takes about 7 ms and ten of them 67 ms; the `fuzzy` query went from 320 ms to 12 ms.

## Consequences

- **Documented divergences.** When two words of a query find the same term at different distances, OpenSearch adds
  both boosts to one clause and scores it with the document frequency of either word, by the order of a hash that
  changes when it restarts. Edgewit scores each with its own. `fuzzy_rewrite` takes what `rewrite` takes in ADR 0080.
- `multi_match` of type `bool_prefix`, `phrase_prefix` and `cross_fields` stayed refused; the next sections add
  them.

## `phrase_prefix` and `bool_prefix` in `multi_match` and `query_string`

- **Each field runs the query it already had:** `match_phrase_prefix`, and `match_bool_prefix` through `search::by_word`.
  `bool_prefix` sums the fields unless `tie_breaker` says otherwise, `phrase_prefix` takes the best.
- **A phrase whose last word is the start of one is one clause.** `match_phrase_prefix` ran a phrase for each word the
  start stood for and summed their scores. Lucene's `MultiPhraseQuery` counts the phrase once, with any of those words
  in its last place, and weighs it by the idf of all of them. `bm25::places` reads such a place. The same documents
  matched before; the scores were lower.
- **An `analyzer` splits the text for a `keyword` too,** as in OpenSearch: each word is a term of its own.
- 7,623 of 7,632 queries of the four types gave OpenSearch 3.10.1's hits and scores. The other 9 look for a phrase, or for
  no word at all, on a field without positions with an `analyzer` given: OpenSearch refuses the first and Edgewit finds
  nothing.

## `cross_fields`

- **Fields that share an analyzer are one field** (`search::cross_fields`). Each word is one clause of a `bool`, found in
  any of them, so `operator` and `minimum_should_match` count words. Groups with different analyzers, and fields that are
  not `text`, are searched apart, and the best group counts. As in OpenSearch, a field without an `analyzer` in its
  mapping is not grouped with one that says `standard`.
- **A word weighs the same in each field.** Otherwise `smith`, rare as a first name, would score higher there than as a
  last name. As Lucene's `BlendedTermQuery`, every field takes the document frequency of the field where the word is most
  common, plus one for each field frequency above its own, and never more than the documents or the words of the
  smallest field.
- In a `query_string`, neighbouring words over one group are clauses that `minimum_should_match` counts.
- 1,906 of 1,908 queries gave OpenSearch 3.10.1's hits and scores; the other 2 are the phrases on a `keyword` described
  above.
- `cutoff_frequency`, deprecated in OpenSearch, is accepted and has no effect in Edgewit, for every type.
