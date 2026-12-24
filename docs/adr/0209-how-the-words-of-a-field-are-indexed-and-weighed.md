# 0209. How the words of a field are indexed and weighed

Status: accepted. Spec §4 (mappings). Continues ADRs 0011, 0196 and 0203.

## Context

`norms` was kept and changed nothing. `similarity: boolean`, `boost`, `index_options` of `docs` or `freqs`, `term_vector`,
`index_phrases`, `index_prefixes` and `fielddata` were refused, so a mapping that has them had to be edited before its documents
could move, and scores differed from OpenSearch's on fields without `norms`.

## Decision

- **Weights change when a query is scored, not in the index.** `norms: false` weighs each text as one word long, `similarity: boolean`
  gives each word the boost alone, and `boost` multiplies the weight of a word or value. The lengths stay in the index, so
  `norms: false` also takes effect on indices that have it already.
- **`index_options: docs` indexes each word of a document once.** Its frequency is then 1 and the length of the text the number of
  its different words, as in Lucene. `freqs` indexes what `positions` does, and phrases are refused. `offsets` and `term_vector`
  only make highlighting faster in OpenSearch: they are kept, shown and change nothing.
- **Pairs and starts are words of their own.** `index_phrases` indexes each two neighbouring words under `<field>._index_phrase`,
  and `index_prefixes` the first `min_chars` to `max_chars` letters of each word under `<field>._index_prefix`. OpenSearch does the
  same, and an exact phrase scores by how rare its pairs are, so only the same words give the same scores. Queries read them where
  OpenSearch does: a `match_phrase` without `slop` and without a missing word before or between its words, and starts of a length that is kept.
- **`fielddata: true` builds a column from the postings** the first time a sort, an aggregation or `docvalue_fields` reads the
  field in a segment. Its memory counts towards `indices.breaker.request.limit`, so a search that needs too much is a 429 and not
  the end of the node. Columns, one per segment and field, stay in memory while they take a quarter of that limit at most; one more
  empties the cache. Nothing is written to disk, so `fielddata` can be turned on for an index that exists. A search that runs out of time while it
  builds one uses the part it has and does not keep it.
- **What a document becomes is counted before anything is copied.** With `copy_to` to 900 fields, 2 MB took the memory of a node. The
  copies, multi-fields, pairs and starts of a document may take 32 MiB, and 4 times its own size besides; more is a 400.
- **A `terms` or `range` on a `boolean` field that leaves one flag is a `term` of it**, with its BM25 score, as in OpenSearch.

## Checked

45 compat tests on OpenSearch 3.10.1: 59 values of 8 parameters on 3 types, 14 updates, 19 queries on 13 fields each, and
11 aggregations on 5 fields and 8 sorts. More than 20,000 random searches over 48 fields gave the same scores to 6 digits, but for the
fuzzy clauses below.

## Consequences

- **Breaking:** `norms` is an unknown parameter on types other than `text`, `match_only_text` and `keyword`, and turning it on,
  or changing `store`, on a mapped field is refused, all as in OpenSearch. `norms: false` changes scores, not matches.
- **Documented divergences** (spec §4): `fielddata_frequency_filter` that leaves words out, `index_options: freqs` on `keyword`
  and an infinite `boost` are refused; so is a document whose copies take more than 32 MiB and 4 times its size; `norms: true` on `keyword` does not change the score of a `fuzzy`; two words of a fuzzy
  `match` that stand for the same word are scored apart; `value_type` is ignored on a field with `fielddata`; `_explain` and
  `_validate` show an `index_prefixes` query under other names.
- `index_prefixes` with its defaults (2 to 5) adds up to 4 words to the index for each word of a text, `index_phrases` one.
