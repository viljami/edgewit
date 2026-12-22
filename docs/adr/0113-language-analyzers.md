# 0113. Language analyzers: `english` and `finnish` first

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0011 and 0044.

## Context

Edgewit refused every language analyzer. A search for `talo` did not find `taloissamme`, which in Finnish makes full-text
search close to useless, and an OpenSearch index with `"analyzer": "english"` could not be created at all.

A stemmer that is almost right is worse than none: a word cut differently on one side is a document that is silently not
found. So the measure is every token of a long word list, compared with OpenSearch.

## Decision

- **`english` and `finnish`,** built from the parts Lucene uses: the `standard` tokenizer, the English possessive (`'s`),
  lower case, Lucene's stop words, and the stemmer.
- **The Finnish stemmer is the `waken_snowball` crate:** Snowball's own generated code, BSD, without dependencies or
  unsafe code. Tried on 84,402 Finnish words, it gave OpenSearch's stem for each. `rust-stemmers`, the better known
  crate, has Snowball's code of 2019, which also cuts numbers (`2000` becomes `200`), and `snowball_stemmers_rs` follows
  a newer Snowball than Lucene does (184 words differ).
- **The English stemmer is written here** (`analysis/porter.rs`), because Lucene's `english` uses Porter's stemmer of
  1980 with changes that Snowball's version lacks (68 of 42,650 words differ).
- **The comparison is a test:** `compat/analyze_languages.rs` sends 25,240 Finnish and 29,417 English words through
  `_analyze` on both servers and compares each token, offset and position. No word differs. The lists are BSD licensed;
  Snowball's present Finnish list is not used, because part of it is under a share-alike licence.
- **Highlighting** marks words through the field's analyzer when it stems, so `runs` marks `Running`.
- **A bug came out with it:** without `explain`, `_analyze` answered the tokens after the first filter only.

## Consequences

- No existing index changes: none could name these analyzers before. An existing field keeps its analyzer; to search it
  by stem, reindex into an index that maps it with one.
- **Upgrade every node of a cluster before creating an index with them.** An older node does not know the names and would
  index its copy with `standard`. The same holds for going back to an older release.
- **Documented divergences:** the other language analyzers are still refused, and so are an index's own `analysis`
  settings, with them `stopwords` and `stem_exclusion`. In `_analyze`, the `stemmer` filters are refused too.
