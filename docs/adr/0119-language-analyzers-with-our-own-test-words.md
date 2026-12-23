# 0119. Five more language analyzers, tested with words of our own

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0113 and 0118.

## Context

ADR 0118 left out Armenian, Basque, Catalan, Estonian and Lithuanian, though their stemmers already agreed with
OpenSearch: Snowball's word lists for them are made from Wikipedia under a share-alike licence, and this repository is
under the MIT licence.

## Decision

- **`armenian`, `basque`, `catalan`, `estonian` and `lithuanian`,** each with Lucene's filters and stop words and the
  `waken_snowball` stemmer. Catalan takes its articles (`d'`, `l'`, `m'`, `n'`, `s'`, `t'`) off a word.
- **The words in CI are our own:** Lucene's stop words, and random syllables with every ending the stemmer looks for,
  about 6,000 words for each language, with OpenSearch's token beside each.
- **Snowball's lists were compared once, outside the repository:** 315,705 words and 125,000 random ones. All agree
  but the Armenian words below.

## Consequences

- No existing index changes, because these names were refused before. Upgrade every node of a cluster before creating an
  index with them, as with ADR 0113.
- **Documented divergence:** OpenSearch splits a word at an Armenian hyphen (`֊`) and makes a token of an accent or
  question mark that stands alone (27 of 101,780 words). The `standard` tokenizer does neither here. It did so before, and
  changing it would change the tokens of existing fields, so it is a question of its own (issue 336; settled by ADR 0177).
- 22 of OpenSearch's analyzers are still refused: `pattern`, `fingerprint` and 20 languages, most of which use stemmers of
  Lucene's own.
