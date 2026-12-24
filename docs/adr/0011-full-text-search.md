# 0011. Full-text search: analyzers, text fields and BM25

Status: accepted (M8). Spec §4 field types, §5 queries (M8).

## Decision

- **Analyzers are Edgewit's own, written to match Lucene's.** `edgewit-core::analysis` has OpenSearch's built-in
  `standard`, `simple`, `whitespace`, `keyword` and `stop` analyzers. `standard` follows Lucene's
  `StandardTokenizer` (Unicode word boundaries from `unicode-segmentation`, with Lucene's own rules for Southeast
  Asian scripts, ideographs, hiragana and emoji, and tokens cut at 255 characters) and lowercases. `stop` drops
  Lucene's English stop words and leaves their positions empty. tantivy's analyzers split text differently, so
  they would give other tokens and other scores. Each analyzer was checked against OpenSearch's `_analyze` output
  on a sample set of texts (Latin, accented, numbers, e-mail addresses, CJK, Thai, emoji); they all match.
  Custom analyzers (`settings.analysis`) are not supported: a mapping that names any other analyzer is refused with
  OpenSearch's `analyzer [x] has not been configured in mappings`.
- **The `text` type.** `mapping::text::TextField` keeps `analyzer`, `search_analyzer` and multi-`fields`. Updates
  follow OpenSearch: `analyzer` cannot change, `search_analyzer` can, and sub-fields can only be added. A text field
  cannot be sorted on or aggregated on (OpenSearch's "Text fields are not optimised" error), since Edgewit has no
  `fielddata`.
- **Storage.** Each document's analyzed text goes into one tantivy JSON field, `_text`, by dotted path, with
  positions. The tokens are analyzed by Edgewit and written as `position, token` pairs, which a tokenizer registered
  on the index (`store::text`) reads back as they are, so tantivy indexes exactly Lucene's tokens. A field's later
  values start 100 positions after the last token of the value before, as Lucene's `position_increment_gap`. Each
  path's length in tokens goes into a second JSON fast field, `_norms`. An index from before M8 is rebuilt from
  `_source` when it opens, as in ADR 0008.
- **Scoring is Lucene's BM25 to the last bit.** `search::bm25` computes OpenSearch's scores, not just their order:
  - the same statistics: documents with at least one token and their total length, over every segment, deleted
    documents included, as Lucene keeps them until segments merge;
  - the same lossy length encoding, `SmallFloat.intToByte4`, and the same 256-entry cache of `1 / (k1 * (1 - b + b
    * length / avgdl))`, with `k1 = 1.2` and `b = 0.75`;
  - the same `f32` arithmetic per term (`weight - weight / (1 + freq * normInverse)`), and `f64` sums rounded to the
    nearest `f32` where Lucene sums in `double` (`f32_of`);
  - Lucene's query rewrites, which change scores: repeated terms in a `match` become one clause with their count as
    boost, and a `bool` inlines a nested pure disjunction (including a `match` with several terms) into its own.
    `search::boolean` sums `must` and `should` as Lucene does. A `bool` of one clause is that clause. It also keeps the
    boost of a `match` apart from the counts of its words, drops clauses that nothing can match, and merges repeated
    `match` clauses of several words. Of 24,000 random `bool` queries, nested up to three deep, all find the same
    documents and 11 have a score that differs in the last digit. Among those are a `bool` that holds an
    empty `bool`, and a `match` with a `minimum_should_match` of 1 beside the same one without, which Lucene tells apart.
  A random corpus of texts and queries scores the same in Edgewit and OpenSearch (180 queries, no differences).
- **`match`.** Analyzed with the field's search analyzer (or `analyzer`), combined with `operator` and
  `minimum_should_match`, with `zero_terms_query` and `lenient`. On a field that is not `text`, `match` is a
  `term` query, as in OpenSearch. (`fuzziness` came with ADR 0116.)
- **`match_phrase`.** The analyzed terms at their relative positions (a stop word's gap stays in the phrase), with
  the sum of their idfs as the phrase's idf; one term is a `term` query. With `slop`, `search::sloppy` follows
  Lucene's `SloppyPhraseMatcher` step by step, repeated terms included, since the order in which it finds
  occurrences decides which ones count; each weighs `1 / (1 + its length)`. A random corpus scores the same as in
  OpenSearch (720 phrase queries, slops 0 to 120, no differences).
- **`multi_match`.** Fields are names or patterns (`title*`, `*`, the default) with `^boost`; patterns expand over
  the mapped fields, multi-fields included, and a field matched twice multiplies its boosts, as OpenSearch's
  `QueryParserHelper`. With `*` the query is lenient unless `lenient` says otherwise. Each field runs `match`
  (`best_fields`, `most_fields`) or `match_phrase` (`phrase`). They combine as Lucene's `DisjunctionMaxQuery`
  (`search::dis_max`: the best score plus `tie_breaker` times the others), except with a `tie_breaker` of 1
  (`most_fields`' default), where OpenSearch builds a `bool` that sums them and Lucene may inline it into a parent
  `bool`. `cross_fields`, `phrase_prefix` and `bool_prefix` came later (ADR 0116).
- **`prefix` and `wildcard`.** On `keyword` and `text` (other types get OpenSearch's `query_shard_exception`),
  `search::term_pattern` walks the field's terms in tantivy's term dictionary from the pattern's literal prefix and
  unions the postings of those that match, with `case_insensitive`. The value is not analyzed, as in OpenSearch.
  Scores are the constant `boost` of OpenSearch's default `constant_score` rewrite; the scoring rewrites
  (`scoring_boolean`, `top_terms_*`) are refused as not supported by Edgewit.
- **`minimum_should_match` is not capped.** As OpenSearch's `Queries.calculateMinShouldMatch`, a value above the
  number of optional clauses matches nothing, and with `operator: and` it counts the optional clauses, of which
  there are none. A `match` of one token is a term query, which it leaves alone.
- **Scores print as Java prints them.** When two shortest decimal texts read back as the same `f32`, Java writes
  the one ending in an even digit and Rust the other, so `_score` is written Java's way.
- **`exists` on `text`.** A value without tokens (`""`, or only stop words) still counts as present, as Lucene keeps
  a norm for it. Lucene counts an `exists` hit total from term statistics in a segment without deleted documents,
  which leave such values out, so `hits.total` and `_count` can be lower than the hits returned. Edgewit reproduces
  that count (`search::hit_count`) for `exists` alone and for the `bool` shapes that Lucene rewrites to it.

## Consequences

- Scores and hit order match OpenSearch, so compat snapshots record scores as they are, unredacted.
- Edgewit computes BM25 itself instead of using tantivy's scorer, and reads lengths from a fast field. This costs a
  column read per matching document; M9 measures it.
- Adding an analyzer means writing it and checking it against `_analyze`; there is no plugin point yet (spec §10).
