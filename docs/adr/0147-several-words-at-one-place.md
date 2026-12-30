# 0147. Several words at one place

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Continues ADR 0140; builds on ADRs 0011, 0026, 0044 and 0116.

## Context

Synonyms, shingles, n-grams and `word_delimiter` give several tokens for one word: `ny` and `new` at the same position, and
`york` at the next. Edgewit read a query as a list of words, one at each position, and refused these filters.

## Decision

- **A token has a position length**, as in Lucene: how many positions it spans. `ny` spans two when `new york` stands beside it.
- **The filters are Lucene's**, rewritten one by one: `synonym` and `synonym_graph` (Solr and WordNet rules), `shingle`,
  `ngram`, `edge_ngram`, `word_delimiter`, `word_delimiter_graph`, `common_grams`, `keyword_repeat`, `remove_duplicates`,
  `multiplexer`, `pattern_capture`, `flatten_graph`, and `preserve_original` of `asciifolding`. Synonym rules go through
  the filters before them, and OpenSearch's refusals of filters that cannot come before are kept.
- **The index is flat; the query is a graph.** An index keeps the position of a token and not its length, so
  OpenSearch and Edgewit both find a phrase across `synonym_graph` tokens of an *indexed* text at the flattened positions.
  The guide says to put synonyms in a `search_analyzer`.
- **`search/stacked.rs` turns the tokens of a query into places.** Words at one place become one term with the blended
  document frequency of a Lucene `SynonymQuery`. A graph is cut where every way through it meets; between two cuts,
  each way is a phrase (`auto_generate_synonyms_phrase_query`, on by default) or its words together. A phrase over a graph runs
  on spans (`search/spans.rs`), scored as Lucene's `SpanNearQuery`.
- **A field's length counts positions, not tokens at the same position**, as Lucene's similarity does (`discountOverlaps`). A
  document whose field has such tokens keeps that length under one more key of `_norms`. Documents without them are written as
  before, and data from earlier versions is read as before: no reindex.
- **A field has all of its parameters:** `search_quote_analyzer` for phrases, before `default_search_quoted` of the index and
  `search_analyzer`; and `position_increment_gap`, 100 unless set. Both queries of the `query_string` family take
  `quote_analyzer` where OpenSearch does.
- **`index.max_shingle_diff`** limits a shingle filter as OpenSearch does, 3 by default.
- **What a filter can make counts against the 256 MB** of ADR 0140. `growth.rs` bounds it from the text's length, so only texts that could pass
  the limit are analyzed twice.

## The comparison

CI compares `_analyze` of every filter, 150 generated searches over synonyms with their scores, and the queries that read several words
at one place, with OpenSearch 3.10.1. Before the merge, thousands of random searches ran on both servers for scores, errors,
`highlight`, `_explain` and `_validate/query`. What still differs is below.

## Consequences

- Upgrade every node of a cluster before creating an index with one of these filters.
- **Documented divergences:**
  - Word lists stay in the index settings: `synonyms_path` and `updateable: true` are refused.
  - A field's `position_increment_gap` below 0 is refused; OpenSearch takes it and refuses documents with several values.
  - A wrong `type_table` rule and a gap that passes the largest integer are a 400; OpenSearch answers a 500.
  - The chains of a `multiplexer` do not see each other's state. In OpenSearch, a `word_delimiter` in one that drops
    a word can fail the request with `Increment must be zero or greater: -1`.
  - A `multiplexer` that names itself, directly or through others, is a 400 (36.2.1). OpenSearch follows the names until its
    stack ends, and its process with it. So is one in more than 20 others, or with more than 1000 filters in it: a few
    definitions that name each other twice would fill the memory.
  - `synonym_analyzer` works in an `_analyze` request; OpenSearch answers a 500.
  - Synonyms on a `keyword` field, which only a query's `analyzer` can give, score 1.
  - `highlight` can mark a longer word where indexed tokens overlap, and marks each word of a synonym
    phrase in a `cross_fields` query, where OpenSearch marks fewer.
  - `_explain` groups some clauses differently; the value is the same. A score can differ in its last decimal.
  - Not there: `condition`, `predicate_token_filter`, `min_hash`, `delimited_payload`, `delimited_term_freq`,
    `type_as_payload`, `concatenate_graph`, the two decompounders, `hunspell` and `kstem`.
