# 0080. Fuzzy terms

Status: accepted. Spec §5 (search). Builds on ADR 0011 (full text and BM25), ADR 0026 (`query_string`) and ADR 0079
(regular expressions). Second half of the fourth milestone of "mappings that tune themselves, and more of
`query_string`".

## Context

Edgewit refused the `fuzzy` query and `term~` in `query_string`. Search boxes send `term~` to forgive typos, and
OpenSearch Dashboards and log tools pass it through. OpenSearch builds a Lucene `FuzzyQuery`: the terms of the field
within an edit distance, rewritten by `top_terms_blended_freqs_N` into term queries, each boosted by how similar the
term is and all given the largest document frequency among them, so a rare typo does not outscore the word it
resembles.

## Decision

- **The terms are found as Lucene finds them** (`search/fuzzy/terms`): restricted Damerau-Levenshtein distance (a
  transposition is one edit unless `transpositions` is `false`), the first `prefix_length` characters shared, at most
  2 edits, `AUTO` and `AUTO:low,high` by the term's length. Each term is boosted `1 - edits / min(length)`; the best
  `max_expansions` by boost are kept, ties to the smaller term.
- **Scores are Lucene's blended rewrite.** On `text`, each term is a BM25 term query with the expansion's largest
  document frequency and the term's boost; on `keyword` the same is computed over the field's own statistics. The
  constant-score `rewrite` values and `top_terms_blended_freqs_N` are read; other scoring rewrites are refused as not
  supported by Edgewit, as for `prefix`, `wildcard` and `regexp`.
- **`term~` and `term~N` in `query_string`** follow Lucene's grammar: the `~` comes before or after `^boost`, `~N`
  allows `min(2, N)` edits (a fraction is truncated), a bare `~` uses the `fuzziness` parameter, and a `~` after a
  pattern changes nothing. The term is lowercased on `text` fields, as the standard analyzer normalizes it. On several
  fields it is a `dis_max` with `tie_breaker`. `fuzziness`, `fuzzy_max_expansions`, `fuzzy_prefix_length`,
  `fuzzy_transpositions` and `fuzzy_rewrite` are read.
- **OpenSearch's errors and leniency.** A field that is neither `keyword` nor `text` fails with OpenSearch's
  "Can only use fuzzy queries on keyword and text fields", unless the query is lenient; `query_string` is lenient by
  default only when its default fields are every field, as in OpenSearch. Bad `fuzziness`, `prefix_length` and
  `max_expansions` give OpenSearch's messages.
- **Highlighting** marks the words within the query's edits.

## Consequences

- `fuzziness` on `match` and `multi_match` stays refused; it can reuse this expansion later. (ADR 0116 does.)
- Expansion scans the term dictionary from the shared prefix, as Lucene's enumerator does without an automaton; a
  short `prefix_length` on a large keyword field is slower, as it is in OpenSearch. (Since ADR 0116 an automaton finds
  the terms.)
