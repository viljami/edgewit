# 0138. Brazilian, CJK, Galician and Greek analyzers, and none for Thai

Status: accepted; its part on Thai is replaced by ADR 0177. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0113, 0118, 0119, 0121 and 0122.

## Context

Five of OpenSearch's 35 language analyzers are left. Brazilian, Galician and Greek have stemmers of their own in Lucene.
CJK has none: it makes a token of each pair of neighbouring Chinese, Japanese or Korean characters. Thai has no spaces, and
Lucene finds its words with the dictionary of the Java runtime.

## Decision

- **Brazilian, Galician and Greek** are written after Lucene's code, with the rules of ADR 0121 and the licence note of
  ADR 0122. The rules for Galician, over 300 with their exceptions, stay data (`stemmer/galician.txt`).
- **`cjk` is one filter** for Lucene's three (width, lower case, pairs), because the pairs need the place of each character
  as it was before its width changed.
- **Thai stays refused.** A dictionary other than Java's splits words elsewhere, so searches would find other documents
  than OpenSearch does. Java's own is not ours to copy.
- **Overlapping words are one mark** in `highlight`, as in OpenSearch.
- **`_analyze` shows OpenSearch's type** for a word of Korean or katakana with something else in it, such as `k간`:
  `<ALPHANUM>`, also with the `standard` analyzer. The type is not stored, so no index changes.
- **The comparison:** 32,016 Portuguese words for Brazilian and for Galician, 90,728 Greek words, about 55,000 random words
  of each, and random text of 260,000 tokens for `cjk`. Every token, offset, type and position is the same. CI compares over
  6,000 words of our own for each language with a stemmer.

## Consequences

- No existing index changes, because these names were refused before. Upgrade every node of a cluster before creating an
  index with them, as with ADR 0113.
- **Documented divergences:** a half width sound mark with no katakana before it is a token of its own, and none in OpenSearch
  (issue 336). A long text without spaces is one fragment.
