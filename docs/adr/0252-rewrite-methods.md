# 0252. The `rewrite` methods

Status: accepted. Spec §5. Amends ADR 0011 and ADR 0080, which refused the scoring methods.

## Context

A `prefix`, `wildcard`, `regexp` or `fuzzy` query stands for the terms that it finds in the index. `rewrite` (`fuzzy_rewrite` in the full-text queries) says how these are scored. Edgewit had the
methods that score a constant and, for fuzzy terms, `top_terms_blended_freqs_N`; it refused `scoring_boolean`, `top_terms_N` and `top_terms_boost_N`, and `query_string` accepted `rewrite`
without effect.

## Decision

- **One place scores the terms** (`search::rewrite`): given the terms with their boosts and the method, it builds the BM25 query that ADR 0011 and ADR 0080 have, with each term's own document
  frequency, the largest among them, or the boost alone. `fuzzy` and the patterns only find the terms.
- **A pattern with such a method lists its terms before the search**, in the order of the index, so that the best `N` of equal boosts are the first `N`. By default nothing is listed: the
  constant score still reads the column or the postings as before, and costs the same.
- **`constant_score_boolean` and `scoring_boolean` are a 400 (`too_many_clauses`) above `indices.query.bool.max_clause_count` terms**, 1024 by default, and the `top_terms` methods keep at most as many.
  Each term counts as a clause of the `bool` around it.
- **A name that is no method fails on the shard**, as in OpenSearch: parsing gives a `Refused` query with OpenSearch's reason, which a term query has only on an index with its field, and a full-text query on any.
- **Fields decide as in OpenSearch.** `wildcard`, `constant_keyword` and a `keyword` without an index score a constant with every method. A `prefix` on `index_prefixes` or `search_as_you_type`
  scores as the one term that the index has for the start. `match_only_text` counts each word of a document once, as a `keyword` does; `fuzzy` on it now scores so too, where it had counted repeated words.
- **`span_multi` keeps the best `N` words** with a `top_terms` method, and every word with any other, for `fuzzy` with a constant method too.
- **`1M` is no length of time**, as in OpenSearch, where `M` stands for months. Edgewit had read a minute. It joins this release because `query_string` makes it a major one already: it obeys `rewrite` now,
  and refuses an unknown method. Requests, settings, conditions and new policies refuse `1M`; saved policies keep their minute, so that no policy stops at an upgrade.

## Where Edgewit differs

- `query_string` without `fields` searches the hidden `_index_prefix` of a text with `index_prefixes` too in OpenSearch, so `dog~1` finds a document that only has `do`. Edgewit searches the text.
- `top_terms_0` finds nothing. OpenSearch fails with a `NullPointerException` (500) when a term matches.
- An unknown method is a 400 on `constant_keyword` and `_index` too, where OpenSearch's `prefix` and `wildcard` do not read it.
- A term that a pattern and a fuzzy term of the same `bool` both find keeps the document frequency of each; OpenSearch takes the first one's.
- Equal clauses of several queries in one `bool` count once towards the limit. OpenSearch counts them before it merges them.
- `_validate/query` with `rewrite=true` shows the pattern, not its terms.

## Consequences

Every `rewrite` that a client or a saved search sends is understood. A method that lists terms reads the dictionary of every segment on each search, so `*word` with `top_terms_N` costs more than with the default.
