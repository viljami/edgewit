# 0122. Nine languages with Lucene's own stemmers and normalization

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0113, 0118, 0119 and 0121.

## Context

Arabic, Bengali, Bulgarian, Czech, Hindi, Indonesian, Latvian, Persian and Sorani use stemmers that exist only in Lucene.
Six of them also write one word in several ways, which Lucene makes one before it stems: Arabic vowel marks, Persian and
Arabic forms of a letter, Hindi and Bengali signs, digits of the script.

## Decision

- **The stemmers are written here after Lucene's code** (`analysis/stemmer/`), with the rules of ADR 0121. So are the
  normalization filters (`analysis/filter/normalization`), among them the general one for the scripts of India.
- **The files name their origin:** they follow code under the Apache licence 2.0, whose text is in
  `analysis/LICENSE-APACHE`.
- **The comparison:** 292,090 words of Snowball's lists for Czech, Hindi, Indonesian and Persian, and random words of each
  language, about 540,000 tokens. Every token, offset and position is the same. CI compares over 6,000 words of our own for
  each, as in ADR 0119.

## Consequences

- No existing index changes, because these names were refused before. Upgrade every node of a cluster before creating an
  index with them, as with ADR 0113.
- **Documented divergence:** a vowel sign without a letter before it is a token of its own, and none in OpenSearch. The
  `standard` tokenizer did so before (issue 336).
- 7 of OpenSearch's analyzers are still refused: `pattern`, `fingerprint`, Brazilian, CJK, Galician, Greek and Thai.
