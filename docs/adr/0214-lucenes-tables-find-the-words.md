# 0214. Lucene's own tables find the words

Status: accepted. Spec §4 (field types), `_analyze`. Replaces the tokenizer of ADR 0011. Continues ADR 0140.

## Context

`classic` and `uax_url_email` were the last of OpenSearch's 15 tokenizers that Edgewit refused. Lucene generates both, and
`standard`, with JFlex: a table says for each state and class of characters which state follows. The rules of
`uax_url_email` name each top-level domain and have quirks that a rewrite would miss.

`standard` was Unicode's word boundaries from the `unicode-segmentation` crate, with corrections. It has a newer version of
Unicode than Lucene: 112 of 1,200 random texts with emoji, combining marks and mixed scripts gave other tokens.

## Decision

- **The tables are Lucene's.** `tokenizer/tables/extract.py` reads them from the source code of Lucene 10.6 and writes three
  files, 98 KB together, compressed with zlib. They are under the Apache licence 2.0, as the lists beside them.
  `tokenizer/scanner.rs` runs them, for all three tokenizers.
- **`standard` uses them too**, and `unicode-segmentation` goes. A megabyte of English takes 20 ms, and took 28 ms.
- **What a scan read in vain is remembered.** After `a_`, each `a` in `a_a_a_a` may start a number that never comes, so Lucene
  reads the rest of the text again from each, 250 billion steps for a megabyte. Edgewit keeps the states of the last 8 scans, and
  one that comes to the same state at the same place takes over its result. A text takes at most 9 steps a byte.
- **`snowball`, the analyzer, is made of parts that are there**: `standard`, the possessive filter for `English` and `Porter`,
  lower case, the stop words of five languages, and the stemmer. `language` has a capital letter, as in OpenSearch.

## Consequences

- 4,500 random texts give the same tokens, offsets, types and positions on both servers, with nine values of
  `max_token_length`; so do 3,299 of 3,300 texts
  of combining marks through 11 analyzers. The other is an emoji with a Hindi vowel sign, whose stem differs.
- Three documented divergences are gone: sound marks after Chinese and Japanese characters, marks with no letter before them,
  and emoji with a joiner at the end.
- An index made before keeps its words. A text with one of those is found as in OpenSearch once it is indexed again
  (`_update_by_query`); all others have the words they had.
- The tables of `uax_url_email` take 2.3 MB of memory from the first use on.
